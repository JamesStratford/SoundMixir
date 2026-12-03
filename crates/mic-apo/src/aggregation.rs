//! COM aggregation for the effect.
//!
//! The audio engine creates effects *aggregated*: it passes its own "outer" object to
//! `CreateInstance` and asks for `IUnknown`, then reaches the effect's interfaces through
//! the outer object. windows-rs objects can't be aggregated, so this wrapper does the
//! COM part by hand and forwards every audio method to an ordinary [`MicMixer`].
//!
//! Layout rules from COM: the wrapper's first slot is a *non-delegating* `IUnknown` that
//! owns the wrapper's lifetime and hands out its interfaces. The `IUnknown` methods on
//! each of those interfaces *delegate* to the outer object, so callers only ever see one
//! identity.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{E_NOINTERFACE, E_POINTER, HANDLE};
use windows::Win32::Media::Audio::Apo::{
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_REG_PROPERTIES, IAudioProcessingObject,
    IAudioProcessingObject_Vtbl, IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectConfiguration_Vtbl, IAudioProcessingObjectRT,
    IAudioProcessingObjectRT_Vtbl, IAudioSystemEffects, IAudioSystemEffects_Vtbl,
    IAudioSystemEffects2, IAudioSystemEffects2_Vtbl,
};
use windows_core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface};

use crate::MicMixer;

/// Interface slots, in the order of the wrapper's vtable pointer fields.
const PROCESSING_SLOT: usize = 1;
const REALTIME_SLOT: usize = 2;
const CONFIGURATION_SLOT: usize = 3;
const EFFECTS_SLOT: usize = 4;

/// The effect's interfaces on the inner, non-aggregated mixer.
struct Forwards {
    processing: IAudioProcessingObject,
    realtime: IAudioProcessingObjectRT,
    configuration: IAudioProcessingObjectConfiguration,
    effects: IAudioSystemEffects2,
}

#[repr(C)]
struct AggregatedMixer {
    non_delegating: &'static IUnknown_Vtbl,
    processing: &'static IAudioProcessingObject_Vtbl,
    realtime: &'static IAudioProcessingObjectRT_Vtbl,
    configuration: &'static IAudioProcessingObjectConfiguration_Vtbl,
    effects: &'static IAudioSystemEffects2_Vtbl,
    references: AtomicU32,
    /// The aggregating object. Not reference counted: it owns us, not the reverse.
    outer: *mut c_void,
    forwards: Forwards,
}

/// Creates the effect inside `outer` and returns its non-delegating `IUnknown`, with
/// one reference held by the caller.
///
/// # Safety
/// `outer` must be a valid `IUnknown` that outlives the returned object, as COM
/// aggregation guarantees.
pub unsafe fn create_aggregated(
    outer: *mut c_void,
    mixer: MicMixer,
) -> windows_core::Result<*mut c_void> {
    let processing: IAudioProcessingObject = mixer.into();
    let forwards = Forwards {
        realtime: processing.cast()?,
        configuration: processing.cast()?,
        effects: processing.cast()?,
        processing,
    };
    let wrapper = Box::new(AggregatedMixer {
        non_delegating: &NON_DELEGATING_VTABLE,
        processing: &PROCESSING_VTABLE,
        realtime: &REALTIME_VTABLE,
        configuration: &CONFIGURATION_VTABLE,
        effects: &EFFECTS_VTABLE,
        references: AtomicU32::new(1),
        outer,
        forwards,
    });
    Ok(Box::into_raw(wrapper).cast())
}

/// The wrapper behind an interface pointer from slot `SLOT`.
///
/// # Safety
/// `this` must be the address of slot `SLOT` in a live [`AggregatedMixer`].
unsafe fn wrapper<'a, const SLOT: usize>(this: *mut c_void) -> &'a AggregatedMixer {
    unsafe {
        &*this
            .cast::<*const c_void>()
            .sub(SLOT)
            .cast::<AggregatedMixer>()
    }
}

fn slot_address(wrapper: &AggregatedMixer, slot: usize) -> *mut c_void {
    let base = std::ptr::from_ref(wrapper).cast::<*const c_void>();
    unsafe { base.add(slot) as *mut c_void }
}

fn outer_vtable(wrapper: &AggregatedMixer) -> &IUnknown_Vtbl {
    unsafe { &**wrapper.outer.cast::<*const IUnknown_Vtbl>() }
}

// ---- Non-delegating IUnknown: the wrapper's own identity and lifetime -------------

static NON_DELEGATING_VTABLE: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: non_delegating_query,
    AddRef: non_delegating_add_ref,
    Release: non_delegating_release,
};

unsafe extern "system" fn non_delegating_query(
    this: *mut c_void,
    interface_id: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if interface_id.is_null() || object.is_null() {
        return E_POINTER;
    }
    let wrapper = unsafe { wrapper::<0>(this) };
    let interface_id = unsafe { *interface_id };
    let slot = match interface_id {
        IUnknown::IID => 0,
        IAudioProcessingObject::IID => PROCESSING_SLOT,
        IAudioProcessingObjectRT::IID => REALTIME_SLOT,
        IAudioProcessingObjectConfiguration::IID => CONFIGURATION_SLOT,
        IAudioSystemEffects::IID | IAudioSystemEffects2::IID => EFFECTS_SLOT,
        _ => {
            unsafe { *object = std::ptr::null_mut() };
            return E_NOINTERFACE;
        }
    };
    unsafe {
        *object = slot_address(wrapper, slot);
        // The returned interface's AddRef is the one that must be balanced: our own
        // count for IUnknown, the outer object's for everything else.
        if slot == 0 {
            non_delegating_add_ref(this);
        } else {
            (outer_vtable(wrapper).AddRef)(wrapper.outer);
        }
    }
    HRESULT(0)
}

unsafe extern "system" fn non_delegating_add_ref(this: *mut c_void) -> u32 {
    let wrapper = unsafe { wrapper::<0>(this) };
    wrapper.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn non_delegating_release(this: *mut c_void) -> u32 {
    let remaining = {
        let wrapper = unsafe { wrapper::<0>(this) };
        wrapper.references.fetch_sub(1, Ordering::Release) - 1
    };
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(unsafe { Box::from_raw(this.cast::<AggregatedMixer>()) });
    }
    remaining
}

// ---- Delegating IUnknown, used by every effect interface ----------------------------

const fn delegating_unknown<const SLOT: usize>() -> IUnknown_Vtbl {
    IUnknown_Vtbl {
        QueryInterface: delegating_query::<SLOT>,
        AddRef: delegating_add_ref::<SLOT>,
        Release: delegating_release::<SLOT>,
    }
}

unsafe extern "system" fn delegating_query<const SLOT: usize>(
    this: *mut c_void,
    interface_id: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    let wrapper = unsafe { wrapper::<SLOT>(this) };
    unsafe { (outer_vtable(wrapper).QueryInterface)(wrapper.outer, interface_id, object) }
}

unsafe extern "system" fn delegating_add_ref<const SLOT: usize>(this: *mut c_void) -> u32 {
    let wrapper = unsafe { wrapper::<SLOT>(this) };
    unsafe { (outer_vtable(wrapper).AddRef)(wrapper.outer) }
}

unsafe extern "system" fn delegating_release<const SLOT: usize>(this: *mut c_void) -> u32 {
    let wrapper = unsafe { wrapper::<SLOT>(this) };
    unsafe { (outer_vtable(wrapper).Release)(wrapper.outer) }
}

// ---- Forwarding to the inner mixer ------------------------------------------------

fn processing(this: *mut c_void) -> &'static IAudioProcessingObject {
    let wrapper: &'static AggregatedMixer = unsafe { wrapper::<PROCESSING_SLOT>(this) };
    &wrapper.forwards.processing
}

static PROCESSING_VTABLE: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: delegating_unknown::<PROCESSING_SLOT>(),
    Reset: processing_reset,
    GetLatency: processing_get_latency,
    GetRegistrationProperties: processing_get_registration_properties,
    Initialize: processing_initialize,
    IsInputFormatSupported: processing_is_input_format_supported,
    IsOutputFormatSupported: processing_is_output_format_supported,
    GetInputChannelCount: processing_get_input_channel_count,
};

unsafe extern "system" fn processing_reset(this: *mut c_void) -> HRESULT {
    let inner = processing(this);
    unsafe { (inner.vtable().Reset)(inner.as_raw()) }
}

unsafe extern "system" fn processing_get_latency(this: *mut c_void, latency: *mut i64) -> HRESULT {
    let inner = processing(this);
    unsafe { (inner.vtable().GetLatency)(inner.as_raw(), latency) }
}

unsafe extern "system" fn processing_get_registration_properties(
    this: *mut c_void,
    properties: *mut *mut APO_REG_PROPERTIES,
) -> HRESULT {
    let inner = processing(this);
    unsafe { (inner.vtable().GetRegistrationProperties)(inner.as_raw(), properties) }
}

unsafe extern "system" fn processing_initialize(
    this: *mut c_void,
    size: u32,
    data: *const u8,
) -> HRESULT {
    let inner = processing(this);
    unsafe { (inner.vtable().Initialize)(inner.as_raw(), size, data) }
}

unsafe extern "system" fn processing_is_input_format_supported(
    this: *mut c_void,
    opposite: *mut c_void,
    requested: *mut c_void,
    supported: *mut *mut c_void,
) -> HRESULT {
    let inner = processing(this);
    unsafe {
        (inner.vtable().IsInputFormatSupported)(inner.as_raw(), opposite, requested, supported)
    }
}

unsafe extern "system" fn processing_is_output_format_supported(
    this: *mut c_void,
    opposite: *mut c_void,
    requested: *mut c_void,
    supported: *mut *mut c_void,
) -> HRESULT {
    let inner = processing(this);
    unsafe {
        (inner.vtable().IsOutputFormatSupported)(inner.as_raw(), opposite, requested, supported)
    }
}

unsafe extern "system" fn processing_get_input_channel_count(
    this: *mut c_void,
    count: *mut u32,
) -> HRESULT {
    let inner = processing(this);
    unsafe { (inner.vtable().GetInputChannelCount)(inner.as_raw(), count) }
}

fn realtime(this: *mut c_void) -> &'static IAudioProcessingObjectRT {
    let wrapper: &'static AggregatedMixer = unsafe { wrapper::<REALTIME_SLOT>(this) };
    &wrapper.forwards.realtime
}

static REALTIME_VTABLE: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl {
    base__: delegating_unknown::<REALTIME_SLOT>(),
    APOProcess: realtime_process,
    CalcInputFrames: realtime_calc_input_frames,
    CalcOutputFrames: realtime_calc_output_frames,
};

unsafe extern "system" fn realtime_process(
    this: *mut c_void,
    input_count: u32,
    inputs: *const *const APO_CONNECTION_PROPERTY,
    output_count: u32,
    outputs: *mut *mut APO_CONNECTION_PROPERTY,
) {
    let inner = realtime(this);
    unsafe {
        (inner.vtable().APOProcess)(inner.as_raw(), input_count, inputs, output_count, outputs)
    }
}

unsafe extern "system" fn realtime_calc_input_frames(this: *mut c_void, frames: u32) -> u32 {
    let inner = realtime(this);
    unsafe { (inner.vtable().CalcInputFrames)(inner.as_raw(), frames) }
}

unsafe extern "system" fn realtime_calc_output_frames(this: *mut c_void, frames: u32) -> u32 {
    let inner = realtime(this);
    unsafe { (inner.vtable().CalcOutputFrames)(inner.as_raw(), frames) }
}

fn configuration(this: *mut c_void) -> &'static IAudioProcessingObjectConfiguration {
    let wrapper: &'static AggregatedMixer = unsafe { wrapper::<CONFIGURATION_SLOT>(this) };
    &wrapper.forwards.configuration
}

static CONFIGURATION_VTABLE: IAudioProcessingObjectConfiguration_Vtbl =
    IAudioProcessingObjectConfiguration_Vtbl {
        base__: delegating_unknown::<CONFIGURATION_SLOT>(),
        LockForProcess: configuration_lock_for_process,
        UnlockForProcess: configuration_unlock_for_process,
    };

unsafe extern "system" fn configuration_lock_for_process(
    this: *mut c_void,
    input_count: u32,
    inputs: *const *const APO_CONNECTION_DESCRIPTOR,
    output_count: u32,
    outputs: *const *const APO_CONNECTION_DESCRIPTOR,
) -> HRESULT {
    let inner = configuration(this);
    unsafe {
        (inner.vtable().LockForProcess)(inner.as_raw(), input_count, inputs, output_count, outputs)
    }
}

unsafe extern "system" fn configuration_unlock_for_process(this: *mut c_void) -> HRESULT {
    let inner = configuration(this);
    unsafe { (inner.vtable().UnlockForProcess)(inner.as_raw()) }
}

static EFFECTS_VTABLE: IAudioSystemEffects2_Vtbl = IAudioSystemEffects2_Vtbl {
    base__: IAudioSystemEffects_Vtbl {
        base__: delegating_unknown::<EFFECTS_SLOT>(),
    },
    GetEffectsList: effects_get_effects_list,
};

unsafe extern "system" fn effects_get_effects_list(
    this: *mut c_void,
    effect_ids: *mut *mut GUID,
    effect_count: *mut u32,
    event: HANDLE,
) -> HRESULT {
    let wrapper: &AggregatedMixer = unsafe { wrapper::<EFFECTS_SLOT>(this) };
    let inner = &wrapper.forwards.effects;
    unsafe { (inner.vtable().GetEffectsList)(inner.as_raw(), effect_ids, effect_count, event) }
}

#[cfg(test)]
mod tests {
    use windows_core::implement;

    use super::*;
    use crate::MIC_MIXER_CLSID;

    /// Stands in for the audio engine's outer object.
    #[implement(IAudioSystemEffects)]
    struct FakeOuter;

    impl windows::Win32::Media::Audio::Apo::IAudioSystemEffects_Impl for FakeOuter_Impl {}

    /// Queries the non-delegating IUnknown for `I`.
    unsafe fn query<I: Interface>(inner: *mut c_void) -> I {
        let mut object = std::ptr::null_mut();
        let result = unsafe { non_delegating_query(inner, &I::IID, &mut object) };
        assert!(result.is_ok(), "{result:?}");
        unsafe { I::from_raw(object) }
    }

    #[test]
    fn interfaces_are_reachable_and_forward_to_the_mixer() {
        let outer: IUnknown = FakeOuter.into();
        unsafe {
            let inner =
                create_aggregated(outer.as_raw(), MicMixer::with_link_name("unused")).unwrap();

            let processing: IAudioProcessingObject = query(inner);
            let properties = processing.GetRegistrationProperties().unwrap();
            assert_eq!((*properties).clsid, MIC_MIXER_CLSID);
            windows::Win32::System::Com::CoTaskMemFree(Some(properties.cast()));

            let realtime: IAudioProcessingObjectRT = query(inner);
            assert_eq!(realtime.CalcInputFrames(480), 480);
            let _configuration: IAudioProcessingObjectConfiguration = query(inner);
            let _effects: IAudioSystemEffects2 = query(inner);
            let _base_effects: IAudioSystemEffects = query(inner);

            let mut missing = std::ptr::null_mut();
            let unknown_interface = GUID::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
            let refused = non_delegating_query(inner, &unknown_interface, &mut missing);
            assert_eq!(refused, E_NOINTERFACE);
            assert!(missing.is_null());

            drop((processing, realtime));
            assert_eq!(non_delegating_release(inner), 0);
        }
    }

    #[test]
    fn class_factory_creates_an_aggregated_effect_like_the_audio_engine() {
        use windows::Win32::System::Com::IClassFactory;
        let outer: IUnknown = FakeOuter.into();
        let mut factory: Option<IClassFactory> = None;
        unsafe {
            let result = crate::DllGetClassObject(
                &MIC_MIXER_CLSID,
                &IClassFactory::IID,
                std::ptr::from_mut(&mut factory).cast(),
            );
            assert!(result.is_ok());
            let inner: IUnknown = factory.unwrap().CreateInstance(&outer).unwrap();
            let processing: IAudioProcessingObject = query(inner.as_raw());
            assert!(processing.GetLatency().is_ok());
        }
    }

    #[test]
    fn interfaces_share_the_outer_identity() {
        let outer: IUnknown = FakeOuter.into();
        unsafe {
            let inner =
                create_aggregated(outer.as_raw(), MicMixer::with_link_name("unused")).unwrap();
            let processing: IAudioProcessingObject = query(inner);
            let identity: IUnknown = processing.cast().unwrap();
            assert_eq!(
                identity.as_raw(),
                outer.as_raw(),
                "one identity: the outer object"
            );
            drop((processing, identity));
            assert_eq!(non_delegating_release(inner), 0);
        }
    }
}
