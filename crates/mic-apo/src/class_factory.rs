use std::ffi::c_void;

use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows_core::{BOOL, GUID, IUnknown, Interface, Ref, implement};

use crate::MicMixer;
use crate::aggregation::create_aggregated;
use crate::debug_log::debug_log;

#[implement(IClassFactory)]
pub struct MicMixerFactory;

impl IClassFactory_Impl for MicMixerFactory_Impl {
    /// The audio engine creates effects aggregated inside its own object; COM tools and
    /// tests may create one on its own.
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface_id: *const GUID,
        object: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        if interface_id.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        let requested = unsafe { *interface_id };
        if let Some(outer) = outer.as_ref() {
            // COM allows aggregation only through IUnknown.
            if requested != IUnknown::IID {
                debug_log(&format!("refused aggregation for interface {requested:?}"));
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let inner =
                unsafe { create_aggregated(outer.as_raw(), MicMixer::for_installed_effect()) }?;
            unsafe { *object = inner };
            debug_log("created inside the audio engine's object");
            return Ok(());
        }
        let mixer: IUnknown = MicMixer::for_installed_effect().into();
        let result = unsafe { mixer.query(interface_id, object) };
        debug_log(&format!("created for interface {requested:?}: {result:?}"));
        result.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> windows_core::Result<()> {
        Ok(())
    }
}
