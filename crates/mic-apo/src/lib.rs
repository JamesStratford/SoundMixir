//! SoundMixir's microphone effect.
//!
//! Windows' audio engine loads this DLL into `audiodg.exe` and runs it on the user's
//! real microphone as an endpoint effect (EFX). For every buffer the microphone
//! captures, it adds whatever the SoundMixir app has written to the shared link, so
//! Discord, Zoom and games hear the voice and SoundMixir's audio together, with no
//! virtual cable and no change of microphone.
//!
//! Registration (COM class, APO properties, the endpoint's effect list) is done by
//! `soundmixir-mic-setup`, not by this DLL.

mod aggregation;
mod class_factory;
mod debug_log;
mod mic_mixer;
mod wave_format;

use std::ffi::c_void;

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, S_FALSE};
use windows::Win32::System::Com::IClassFactory;
use windows_core::{GUID, HRESULT, Interface};

pub use mic_mixer::MicMixer;

/// The effect's COM class id, as the installer registers it.
pub const MIC_MIXER_CLSID: GUID = GUID::from_u128(mic_link::MIC_MIXER_CLSID);

/// Standard COM entry point: hands Windows a factory for [`MicMixer`].
///
/// # Safety
/// Called by COM with valid pointers, per the `DllGetClassObject` contract.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    class_id: *const GUID,
    interface_id: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class_id.is_null() || interface_id.is_null() || object.is_null() {
        return E_POINTER;
    }
    unsafe {
        *object = std::ptr::null_mut();
        if *class_id != MIC_MIXER_CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        debug_log::debug_log("loaded by the audio engine");
        let factory: IClassFactory = class_factory::MicMixerFactory.into();
        factory.query(interface_id, object)
    }
}

/// The audio engine keeps effects loaded for its lifetime; never offer to unload.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
