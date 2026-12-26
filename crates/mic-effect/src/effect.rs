use std::{
    cell::UnsafeCell,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    ptr, slice,
    sync::atomic::{AtomicBool, Ordering::SeqCst},
};

use hollerboard_link::{Reader, Section};
use windows::{
    Win32::{
        Foundation::{E_OUTOFMEMORY, E_POINTER, HANDLE},
        Media::{
            Audio::Apo::{
                APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG, APO_FLAG_DEFAULT,
                APO_FLAG_INPLACE, APO_REG_PROPERTIES, APOERR_ALREADY_UNLOCKED, APOERR_APO_LOCKED,
                APOERR_FORMAT_NOT_SUPPORTED, APOERR_NUM_CONNECTIONS_INVALID, BUFFER_SILENT, BUFFER_VALID,
                IAudioMediaType, IAudioProcessingObject, IAudioProcessingObject_Impl,
                IAudioProcessingObjectConfiguration_Impl, IAudioProcessingObjectRT_Impl,
                IAudioSystemEffects_Impl, IAudioSystemEffects2_Impl, UNCOMPRESSEDAUDIOFORMAT,
            },
            Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        },
        System::Com::CoTaskMemAlloc,
    },
    core::{GUID, Interface, Ref, Result},
};

use crate::aggregate::Header;

#[cfg(not(test))]
use {
    std::{ffi::OsString, os::windows::ffi::OsStringExt},
    windows::{
        Win32::{
            Foundation::HMODULE,
            System::LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                GetModuleFileNameW, GetModuleHandleExW,
            },
        },
        core::PCWSTR,
    },
};

pub const CLSID: GUID = GUID::from_u128(0x5f1d7c1e_8a0b_4c55_9d43_2b7e60f1a9c4);
pub const FRIENDLY_NAME: &str = "Hollerboard microphone effect";
pub const INTERFACE: GUID = IAudioProcessingObject::IID;
pub const COPYRIGHT: &str = "Copyright 2026 Tsprnay";

/// The shared file lies next to this library.
#[cfg(not(test))]
fn section_path() -> Option<PathBuf> {
    let mut module = HMODULE::default();
    let mut buffer = [0u16; 1024];
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: the address belongs to this library, and the buffer is large enough for its length.
    let length = unsafe {
        GetModuleHandleExW(flags, PCWSTR(section_path as *const u16), &mut module).ok()?;
        GetModuleFileNameW(Some(module), &mut buffer) as usize
    };
    let library = PathBuf::from(OsString::from_wide(buffer.get(..length)?));
    Some(library.with_file_name(hollerboard_link::SECTION_FILE))
}

#[cfg(test)]
pub static TEST_SECTION: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

#[cfg(test)]
fn section_path() -> Option<PathBuf> {
    TEST_SECTION.lock().unwrap().clone()
}

struct Stream {
    section: Option<Section>,
    reader: Option<Reader>,
    channels: usize,
    capacity: usize,
}

#[repr(C)]
pub struct MicrophoneEffect {
    pub header: Header,
    locked: AtomicBool,
    /// Written only while unlocked and used by `APOProcess` only while locked.
    /// The audio engine guarantees that these calls never overlap.
    stream: UnsafeCell<Stream>,
}

impl MicrophoneEffect {
    pub fn new() -> Self {
        Self {
            header: Header::new(),
            locked: AtomicBool::new(false),
            stream: UnsafeCell::new(Stream { section: None, reader: None, channels: 0, capacity: 0 }),
        }
    }
}

fn describe(format: &IAudioMediaType) -> Result<UNCOMPRESSEDAUDIOFORMAT> {
    let mut description = UNCOMPRESSEDAUDIOFORMAT::default();
    // SAFETY: the pointer is valid for the duration of the call.
    unsafe { format.GetUncompressedAudioFormat(&mut description)? };
    Ok(description)
}

/// The effect works on 32-bit float samples and never converts between formats.
fn negotiate(opposite: Ref<IAudioMediaType>, requested: Ref<IAudioMediaType>) -> Result<IAudioMediaType> {
    let requested = requested.ok()?;
    let format = describe(requested)?;
    let is_float =
        format.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && format.dwBytesPerSampleContainer == 4;
    let mut supported = is_float && format.dwSamplesPerFrame > 0;
    if let Some(opposite) = opposite.as_ref() {
        let opposite = describe(opposite)?;
        supported &= opposite.guidFormatType == format.guidFormatType
            && opposite.dwSamplesPerFrame == format.dwSamplesPerFrame
            && opposite.fFramesPerSecond == format.fFramesPerSecond;
    }
    if supported { Ok(requested.clone()) } else { Err(APOERR_FORMAT_NOT_SUPPORTED.into()) }
}

impl IAudioProcessingObject_Impl for MicrophoneEffect {
    fn Reset(&self) -> Result<()> {
        Ok(())
    }

    fn GetLatency(&self) -> Result<i64> {
        Ok(0)
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        let properties = registration();
        // SAFETY: the block is large enough, and the caller frees it as the interface requires.
        unsafe {
            let memory = CoTaskMemAlloc(size_of::<APO_REG_PROPERTIES>()).cast::<APO_REG_PROPERTIES>();
            if memory.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            memory.write(properties);
            Ok(memory)
        }
    }

    fn Initialize(&self, _size: u32, _data: *const u8) -> Result<()> {
        Ok(())
    }

    fn IsInputFormatSupported(
        &self,
        output: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        negotiate(output, requested)
    }

    fn IsOutputFormatSupported(
        &self,
        input: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        negotiate(input, requested)
    }

    fn GetInputChannelCount(&self) -> Result<u32> {
        // SAFETY: called from the control thread, which never overlaps with changes to the stream.
        Ok(unsafe { &*self.stream.get() }.channels as u32)
    }
}

impl IAudioProcessingObjectConfiguration_Impl for MicrophoneEffect {
    fn LockForProcess(
        &self,
        input_count: u32,
        inputs: *const *const APO_CONNECTION_DESCRIPTOR,
        output_count: u32,
        outputs: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        if self.locked.load(SeqCst) {
            return Err(APOERR_APO_LOCKED.into());
        }
        if input_count != 1 || output_count != 1 {
            return Err(APOERR_NUM_CONNECTIONS_INVALID.into());
        }
        // SAFETY: the engine passes one valid descriptor per connection.
        let (input, output) = unsafe {
            let first =
                |list: *const *const APO_CONNECTION_DESCRIPTOR| list.as_ref().and_then(|item| item.as_ref());
            (first(inputs).ok_or(E_POINTER)?, first(outputs).ok_or(E_POINTER)?)
        };
        let format = describe(input.pFormat.as_ref().ok_or(E_POINTER)?)?;
        let target = describe(output.pFormat.as_ref().ok_or(E_POINTER)?)?;
        if format.guidFormatType != KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            || format.dwBytesPerSampleContainer != 4
            || format.dwSamplesPerFrame == 0
            || target.guidFormatType != format.guidFormatType
            || target.dwSamplesPerFrame != format.dwSamplesPerFrame
        {
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        }

        let channels = format.dwSamplesPerFrame as usize;
        // Without shared memory the microphone still works, only without sounds.
        let section = section_path().and_then(|path| Section::open(&path).ok());
        let reader =
            section.as_ref().map(|section| Reader::new(section, format.fFramesPerSecond as u32, channels));
        let capacity = input.u32MaxFrameCount.min(output.u32MaxFrameCount) as usize;
        // SAFETY: the effect is unlocked, so nothing else uses the stream.
        unsafe { *self.stream.get() = Stream { section, reader, channels, capacity } };
        self.locked.store(true, SeqCst);
        Ok(())
    }

    fn UnlockForProcess(&self) -> Result<()> {
        if !self.locked.swap(false, SeqCst) {
            return Err(APOERR_ALREADY_UNLOCKED.into());
        }
        // SAFETY: the engine has stopped processing before it unlocks the effect.
        let stream = unsafe { &mut *self.stream.get() };
        stream.reader = None;
        stream.section = None;
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for MicrophoneEffect {
    fn APOProcess(
        &self,
        input_count: u32,
        inputs: *const *const APO_CONNECTION_PROPERTY,
        output_count: u32,
        outputs: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if input_count == 0 || output_count == 0 || !self.locked.load(SeqCst) {
            return;
        }
        // A panic must not reach the audio service.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: the engine passes valid connections, and the stream is ours while locked.
            unsafe {
                let input = (*inputs).as_ref();
                let output = (*outputs).as_mut();
                if let (Some(input), Some(output)) = (input, output) {
                    process(&mut *self.stream.get(), input, output);
                }
            }
        }));
    }

    fn CalcInputFrames(&self, output_frames: u32) -> u32 {
        output_frames
    }

    fn CalcOutputFrames(&self, input_frames: u32) -> u32 {
        input_frames
    }
}

/// # Safety
/// Both connections must describe buffers that hold the number of samples agreed on when locking.
unsafe fn process(
    stream: &mut Stream,
    input: &APO_CONNECTION_PROPERTY,
    output: &mut APO_CONNECTION_PROPERTY,
) {
    let frames = (input.u32ValidFrameCount as usize).min(stream.capacity);
    let samples = frames * stream.channels;
    output.u32ValidFrameCount = frames as u32;
    if samples == 0 || output.pBuffer == 0 {
        output.u32BufferFlags = input.u32BufferFlags;
        return;
    }

    let silent = input.u32BufferFlags != BUFFER_VALID || input.pBuffer == 0;
    let target = output.pBuffer as *mut f32;
    // SAFETY: the caller guarantees the size. `copy` allows for processing in place.
    let voice = unsafe {
        if silent {
            ptr::write_bytes(target, 0, samples);
        } else if input.pBuffer != output.pBuffer {
            ptr::copy(input.pBuffer as *const f32, target, samples);
        }
        slice::from_raw_parts_mut(target, samples)
    };
    let mixed = match (&stream.section, &mut stream.reader) {
        (Some(section), Some(reader)) => reader.mix(section, voice),
        _ => false,
    };
    output.u32BufferFlags = if silent && !mixed { BUFFER_SILENT } else { BUFFER_VALID };
}

impl IAudioSystemEffects_Impl for MicrophoneEffect {}

impl IAudioSystemEffects2_Impl for MicrophoneEffect {
    fn GetEffectsList(&self, effects: *mut *mut GUID, count: *mut u32, _changed: HANDLE) -> Result<()> {
        if effects.is_null() || count.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: both pointers were checked.
        unsafe {
            *effects = ptr::null_mut();
            *count = 0;
        }
        Ok(())
    }
}

fn registration() -> APO_REG_PROPERTIES {
    APO_REG_PROPERTIES {
        clsid: CLSID,
        Flags: APO_FLAG(APO_FLAG_DEFAULT.0 | APO_FLAG_INPLACE.0),
        szFriendlyName: wide(FRIENDLY_NAME),
        szCopyrightInfo: wide(COPYRIGHT),
        u32MajorVersion: 1,
        u32MinorVersion: 0,
        u32MinInputConnections: 1,
        u32MaxInputConnections: 1,
        u32MinOutputConnections: 1,
        u32MaxOutputConnections: 1,
        u32MaxInstances: u32::MAX,
        u32NumAPOInterfaces: 1,
        iidAPOInterfaceList: [INTERFACE],
    }
}

fn wide(text: &str) -> [u16; 256] {
    let mut buffer = [0; 256];
    for (slot, unit) in buffer.iter_mut().zip(text.encode_utf16().take(255)) {
        *slot = unit;
    }
    buffer
}
