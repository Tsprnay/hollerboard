use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, S_FALSE},
        System::Com::{IClassFactory, IClassFactory_Impl},
    },
    core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement},
};

use crate::{aggregate, effect::CLSID};

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        // SAFETY: COM passes valid pointers.
        unsafe {
            // An object that embeds the effect may only ask for its inner `IUnknown`.
            if outer.is_some() && *interface != IUnknown::IID {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            aggregate::create(outer.as_ref()).query(interface, object).ok()
        }
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// # Safety
/// Called by COM with valid pointers.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: the pointers were checked, and COM keeps them valid during the call.
    unsafe {
        *object = std::ptr::null_mut();
        if *class != CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        IUnknown::from(Factory).query(interface, object)
    }
}

/// The library stays loaded until the audio service lets go of the process.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[cfg(test)]
mod tests {
    use std::{
        mem::ManuallyDrop,
        ptr,
        sync::atomic::{AtomicU32, Ordering::SeqCst},
    };

    use hollerboard_link::Section;
    use windows::{
        Win32::Media::{
            Audio::{
                Apo::{
                    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, BUFFER_SILENT, BUFFER_VALID,
                    IAudioMediaType, IAudioMediaType_Impl, IAudioProcessingObject,
                    IAudioProcessingObjectConfiguration, IAudioProcessingObjectRT, IAudioSystemEffects,
                    IAudioSystemEffects2, UNCOMPRESSEDAUDIOFORMAT,
                },
                WAVEFORMATEX,
            },
            KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM,
            Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        },
        core::IUnknown_Vtbl,
    };

    use super::*;
    use crate::effect::TEST_SECTION;

    #[implement(IAudioMediaType)]
    struct Format(UNCOMPRESSEDAUDIOFORMAT);

    impl IAudioMediaType_Impl for Format_Impl {
        fn IsCompressedFormat(&self) -> Result<BOOL> {
            Ok(false.into())
        }
        fn IsEqual(&self, _other: Ref<IAudioMediaType>) -> Result<u32> {
            Ok(0)
        }
        fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
            ptr::null_mut()
        }
        fn GetUncompressedAudioFormat(&self, format: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
            unsafe { *format = self.0 };
            Ok(())
        }
    }

    fn format(kind: GUID, rate: f32, channels: u32) -> IAudioMediaType {
        Format(UNCOMPRESSEDAUDIOFORMAT {
            guidFormatType: kind,
            dwSamplesPerFrame: channels,
            dwBytesPerSampleContainer: 4,
            dwValidBitsPerSample: 32,
            fFramesPerSecond: rate,
            dwChannelMask: 0,
        })
        .into()
    }

    fn create() -> IAudioProcessingObject {
        unsafe {
            let mut factory = ptr::null_mut();
            DllGetClassObject(&CLSID, &IClassFactory::IID, &mut factory).unwrap();
            IClassFactory::from_raw(factory).CreateInstance(None).unwrap()
        }
    }

    fn descriptor(format: &IAudioMediaType, buffer: &[f32], frames: u32) -> APO_CONNECTION_DESCRIPTOR {
        APO_CONNECTION_DESCRIPTOR {
            pBuffer: buffer.as_ptr() as usize,
            u32MaxFrameCount: frames,
            pFormat: ManuallyDrop::new(Some(format.clone())),
            ..Default::default()
        }
    }

    #[test]
    fn exposes_the_interfaces_the_engine_asks_for() {
        let effect = create();
        effect.cast::<IAudioProcessingObjectRT>().unwrap();
        effect.cast::<IAudioProcessingObjectConfiguration>().unwrap();
        effect.cast::<IAudioSystemEffects>().unwrap();
        effect.cast::<IAudioSystemEffects2>().unwrap();
        unsafe {
            let properties = effect.GetRegistrationProperties().unwrap();
            assert_eq!((*properties).clsid, CLSID);
            windows::Win32::System::Com::CoTaskMemFree(Some(properties.cast()));
            let mut object = ptr::null_mut();
            let other = GUID::from_u128(1);
            assert_eq!(
                DllGetClassObject(&other, &IClassFactory::IID, &mut object),
                CLASS_E_CLASSNOTAVAILABLE
            );
        }
    }

    /// Embeds the effect the way the audio engine does.
    #[repr(C)]
    struct Engine {
        table: &'static IUnknown_Vtbl,
        references: AtomicU32,
        effect: Option<IUnknown>,
    }

    static ENGINE: IUnknown_Vtbl =
        IUnknown_Vtbl { QueryInterface: engine_query, AddRef: engine_add, Release: engine_release };

    unsafe extern "system" fn engine_query(
        this: *mut c_void,
        id: *const GUID,
        object: *mut *mut c_void,
    ) -> HRESULT {
        unsafe {
            if *id == IUnknown::IID {
                engine_add(this);
                *object = this;
                return HRESULT(0);
            }
            (*this.cast::<Engine>()).effect.as_ref().unwrap().query(id, object)
        }
    }

    unsafe extern "system" fn engine_add(this: *mut c_void) -> u32 {
        unsafe { &(*this.cast::<Engine>()).references }.fetch_add(1, SeqCst) + 1
    }

    unsafe extern "system" fn engine_release(this: *mut c_void) -> u32 {
        unsafe { &(*this.cast::<Engine>()).references }.fetch_sub(1, SeqCst) - 1
    }

    #[test]
    fn can_be_embedded_by_the_engine() {
        let mut engine = Engine { table: &ENGINE, references: AtomicU32::new(1), effect: None };
        let this: *mut c_void = (&raw mut engine).cast();
        unsafe {
            let outer = ManuallyDrop::new(IUnknown::from_raw(this));
            let mut factory = ptr::null_mut();
            DllGetClassObject(&CLSID, &IClassFactory::IID, &mut factory).unwrap();
            let factory = IClassFactory::from_raw(factory);
            assert!(factory.CreateInstance::<_, IAudioProcessingObject>(&*outer).is_err());
            let effect: IUnknown = factory.CreateInstance(&*outer).unwrap();
            (*this.cast::<Engine>()).effect = Some(effect);

            let object: IAudioProcessingObject = outer.cast().unwrap();
            let realtime: IAudioProcessingObjectRT = object.cast().unwrap();
            let effects: IAudioSystemEffects = realtime.cast().unwrap();
            assert_eq!(effects.cast::<IUnknown>().unwrap().as_raw(), this);
            assert_eq!(realtime.CalcInputFrames(480), 480);
            assert_eq!((*this.cast::<Engine>()).references.load(SeqCst), 4);
            drop((object, realtime, effects));
            assert_eq!((*this.cast::<Engine>()).references.load(SeqCst), 1);
            (*this.cast::<Engine>()).effect = None;
        }
        assert!(ptr::eq(engine.table, &ENGINE));
    }

    #[test]
    fn accepts_only_matching_float_formats() {
        let effect = create();
        let float = format(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, 48_000.0, 2);
        let slower = format(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, 44_100.0, 2);
        let integer = format(KSDATAFORMAT_SUBTYPE_PCM, 48_000.0, 2);
        unsafe {
            assert!(effect.IsInputFormatSupported(None, &float).is_ok());
            assert!(effect.IsOutputFormatSupported(&float, &float).is_ok());
            assert!(effect.IsInputFormatSupported(&float, &slower).is_err());
            assert!(effect.IsInputFormatSupported(None, &integer).is_err());
        }
    }

    #[test]
    fn adds_sound_to_the_voice_like_the_engine_would() {
        const FRAMES: usize = 480;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("shared.bin");
        let app = Section::create(&path).unwrap();
        *TEST_SECTION.lock().unwrap() = Some(path);
        let effect = create();
        let configuration: IAudioProcessingObjectConfiguration = effect.cast().unwrap();
        let realtime: IAudioProcessingObjectRT = effect.cast().unwrap();
        let float = format(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, 48_000.0, 2);
        let mut microphone = vec![0.25f32; FRAMES * 2];
        let mut result = vec![0.0f32; FRAMES * 2];

        let process = |microphone: &mut [f32], result: &mut [f32], flags, frames: usize| {
            let input = APO_CONNECTION_PROPERTY {
                pBuffer: microphone.as_mut_ptr() as usize,
                u32ValidFrameCount: frames as u32,
                u32BufferFlags: flags,
                ..Default::default()
            };
            let mut output =
                APO_CONNECTION_PROPERTY { pBuffer: result.as_mut_ptr() as usize, ..Default::default() };
            unsafe { realtime.APOProcess(1, &(&raw const input), 1, &mut (&raw mut output)) };
            (output.u32BufferFlags, output.u32ValidFrameCount)
        };

        // Not locked yet, so nothing may happen.
        process(&mut microphone, &mut result, BUFFER_VALID, FRAMES);
        assert!(result.iter().all(|&sample| sample == 0.0));

        let mut input = descriptor(&float, &microphone, FRAMES as u32);
        let mut output = descriptor(&float, &result, FRAMES as u32);
        unsafe { configuration.LockForProcess(&[&raw const input], &[&raw const output]).unwrap() };
        assert!(unsafe { configuration.LockForProcess(&[&raw const input], &[&raw const output]) }.is_err());

        assert_eq!(process(&mut microphone, &mut result, BUFFER_VALID, FRAMES), (BUFFER_VALID, 480));
        assert_eq!(result, microphone);
        assert_eq!(process(&mut microphone, &mut result, BUFFER_SILENT, FRAMES), (BUFFER_SILENT, 480));

        app.set_mic_gain(1.0);
        for _ in 0..20 {
            app.write(&[[0.5, -0.5]; FRAMES]);
            assert_eq!(process(&mut microphone, &mut result, BUFFER_VALID, FRAMES).0, BUFFER_VALID);
        }
        assert!((result[FRAMES] - 0.75).abs() < 1e-3);
        assert!((result[FRAMES + 1] + 0.25).abs() < 1e-3);

        // More frames than agreed must not overrun the buffer.
        assert_eq!(process(&mut microphone, &mut result, BUFFER_VALID, FRAMES * 10).1, 480);

        unsafe {
            configuration.UnlockForProcess().unwrap();
            assert!(configuration.UnlockForProcess().is_err());
            ManuallyDrop::drop(&mut input.pFormat);
            ManuallyDrop::drop(&mut output.pFormat);
        }
    }
}
