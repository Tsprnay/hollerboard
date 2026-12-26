//! COM plumbing of the effect.
//!
//! The audio engine embeds effects into an object of its own (COM aggregation), which the
//! `implement` macro does not support. Interface calls therefore go to the outer object, and
//! only the inner `IUnknown`, the first field of [`MicrophoneEffect`], counts references.

use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicU32, Ordering::SeqCst, fence},
};

use windows::{
    Win32::{
        Foundation::{E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
        Media::Audio::Apo::{
            IAudioProcessingObject_Vtbl, IAudioProcessingObjectConfiguration_Vtbl,
            IAudioProcessingObjectRT_Vtbl, IAudioSystemEffects2_Vtbl,
        },
    },
    core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, IUnknownImpl, Interface},
};
use windows_core::{ComObject, ComObjectInner};

use crate::effect::MicrophoneEffect;

static INNER: IUnknown_Vtbl = IUnknown_Vtbl { QueryInterface: query, AddRef: add_ref, Release: release };
static OBJECT: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl::new::<MicrophoneEffect, -1>();
static REALTIME: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl::new::<MicrophoneEffect, -2>();
static CONFIGURATION: IAudioProcessingObjectConfiguration_Vtbl =
    IAudioProcessingObjectConfiguration_Vtbl::new::<MicrophoneEffect, -3>();
static EFFECTS: IAudioSystemEffects2_Vtbl = IAudioSystemEffects2_Vtbl::new::<MicrophoneEffect, -4>();

/// Must stay the first field of a `repr(C)` struct: the offsets above count its pointers.
#[repr(C)]
pub struct Header {
    inner: &'static IUnknown_Vtbl,
    object: &'static IAudioProcessingObject_Vtbl,
    realtime: &'static IAudioProcessingObjectRT_Vtbl,
    configuration: &'static IAudioProcessingObjectConfiguration_Vtbl,
    effects: &'static IAudioSystemEffects2_Vtbl,
    outer: *mut c_void,
    references: AtomicU32,
}

impl Header {
    pub fn new() -> Self {
        Self {
            inner: &INNER,
            object: &OBJECT,
            realtime: &REALTIME,
            configuration: &CONFIGURATION,
            effects: &EFFECTS,
            outer: ptr::null_mut(),
            references: AtomicU32::new(1),
        }
    }

    fn outer_table(&self) -> &IUnknown_Vtbl {
        // SAFETY: the outer object outlives the effect, and every COM object starts with a table.
        unsafe { &**self.outer.cast::<*const IUnknown_Vtbl>() }
    }
}

/// Creates an effect and returns its inner `IUnknown`.
pub fn create(outer: Option<&IUnknown>) -> IUnknown {
    let effect = Box::into_raw(Box::new(MicrophoneEffect::new()));
    // SAFETY: the effect was just created. Its first field is a table of `IUnknown`.
    unsafe {
        (*effect).header.outer = outer.map_or(effect.cast(), Interface::as_raw);
        IUnknown::from_raw(effect.cast())
    }
}

unsafe extern "system" fn query(this: *mut c_void, id: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if id.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: `this` is an effect made by `create`, and the pointers were checked.
    unsafe {
        let header = &raw const (*this.cast::<MicrophoneEffect>()).header;
        let id = &*id;
        *object = if *id == IUnknown::IID {
            this
        } else if IAudioProcessingObject_Vtbl::matches(id) {
            (&raw const (*header).object).cast_mut().cast()
        } else if IAudioProcessingObjectRT_Vtbl::matches(id) {
            (&raw const (*header).realtime).cast_mut().cast()
        } else if IAudioProcessingObjectConfiguration_Vtbl::matches(id) {
            (&raw const (*header).configuration).cast_mut().cast()
        } else if IAudioSystemEffects2_Vtbl::matches(id) {
            (&raw const (*header).effects).cast_mut().cast()
        } else {
            ptr::null_mut()
        };
        if (*object).is_null() {
            return E_NOINTERFACE;
        }
        // The new reference belongs to whichever object the interface reports to.
        if *object == this {
            add_ref(this);
        } else {
            (*this.cast::<MicrophoneEffect>()).AddRef();
        }
    }
    S_OK
}

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is an effect made by `create`.
    unsafe { &(*this.cast::<MicrophoneEffect>()).header.references }.fetch_add(1, SeqCst) + 1
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    let effect = this.cast::<MicrophoneEffect>();
    // SAFETY: the box is freed exactly once, with the last reference.
    unsafe {
        let left = (*effect).header.references.fetch_sub(1, SeqCst) - 1;
        if left == 0 {
            fence(SeqCst);
            drop(Box::from_raw(effect));
        }
        left
    }
}

/// These are the calls that arrive through the audio interfaces.
impl IUnknownImpl for MicrophoneEffect {
    type Impl = Self;

    fn get_impl(&self) -> &Self {
        self
    }

    fn get_impl_mut(&mut self) -> &mut Self {
        self
    }

    fn into_inner(self) -> Self {
        self
    }

    unsafe fn QueryInterface(&self, id: *const GUID, object: *mut *mut c_void) -> HRESULT {
        // SAFETY: passed on unchanged.
        unsafe { (self.header.outer_table().QueryInterface)(self.header.outer, id, object) }
    }

    fn AddRef(&self) -> u32 {
        // SAFETY: the outer object is alive.
        unsafe { (self.header.outer_table().AddRef)(self.header.outer) }
    }

    unsafe fn Release(this: *mut Self) -> u32 {
        // SAFETY: the call may free the effect, so nothing is borrowed from it.
        unsafe {
            let outer = (*this).header.outer;
            let table = *outer.cast::<*const IUnknown_Vtbl>();
            ((*table).Release)(outer)
        }
    }

    fn is_reference_count_one(&self) -> bool {
        self.header.references.load(SeqCst) == 1
    }

    unsafe fn GetTrustLevel(&self, _value: *mut i32) -> HRESULT {
        E_NOTIMPL
    }

    fn to_object(&self) -> ComObject<Self> {
        unimplemented!("the effect is only created by its class factory")
    }
}

impl ComObjectInner for MicrophoneEffect {
    type Outer = Self;

    fn into_object(self) -> ComObject<Self> {
        unimplemented!("the effect is only created by its class factory")
    }
}
