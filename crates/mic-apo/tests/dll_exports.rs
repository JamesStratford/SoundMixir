//! Loads the built effect DLL and drives it through its exported COM entry points, the
//! way `audiodg.exe` does. Unit tests call the Rust functions directly; this checks
//! the exports themselves: names, calling convention and the objects they hand out.

use std::ffi::c_void;
use std::path::PathBuf;

use soundmixir_mic_apo::MIC_MIXER_CLSID;
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, FreeLibrary, HMODULE};
use windows::Win32::Media::Audio::Apo::{APO_FLAG_INPLACE, IAudioProcessingObject};
use windows::Win32::System::Com::{CoTaskMemFree, IClassFactory};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_core::{GUID, HRESULT, HSTRING, Interface, PCSTR, s};

type GetClassObject =
    unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
type CanUnloadNow = unsafe extern "system" fn() -> HRESULT;

/// The effect DLL Cargo built next to this test, loaded for the test's lifetime.
struct EffectDll(HMODULE);

impl EffectDll {
    fn load() -> EffectDll {
        let path = effect_dll_path();
        let module = unsafe { LoadLibraryW(&HSTRING::from(path.as_os_str())) }
            .unwrap_or_else(|error| panic!("loading {}: {error}", path.display()));
        EffectDll(module)
    }

    fn export(&self, name: PCSTR) -> unsafe extern "system" fn() -> isize {
        unsafe { GetProcAddress(self.0, name) }
            .unwrap_or_else(|| panic!("{} is not exported", unsafe { name.display() }))
    }

    fn get_class_object(&self) -> GetClassObject {
        unsafe { std::mem::transmute(self.export(s!("DllGetClassObject"))) }
    }

    fn can_unload_now(&self) -> CanUnloadNow {
        unsafe { std::mem::transmute(self.export(s!("DllCanUnloadNow"))) }
    }

    fn class_factory(&self, class_id: &GUID) -> Result<IClassFactory, HRESULT> {
        let mut factory: Option<IClassFactory> = None;
        let result = unsafe {
            (self.get_class_object())(
                class_id,
                &IClassFactory::IID,
                std::ptr::from_mut(&mut factory).cast(),
            )
        };
        match factory {
            Some(factory) if result.is_ok() => Ok(factory),
            _ => Err(result),
        }
    }
}

impl Drop for EffectDll {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

/// Cargo puts the cdylib in the same `deps` folder as this test executable.
fn effect_dll_path() -> PathBuf {
    let test_exe = std::env::current_exe().unwrap();
    let deps = test_exe.parent().unwrap();
    [deps, deps.parent().unwrap()]
        .iter()
        .map(|folder| folder.join("soundmixir_mic_apo.dll"))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("soundmixir_mic_apo.dll not found near {}", deps.display()))
}

#[test]
fn exported_factory_creates_the_registered_effect() {
    let dll = EffectDll::load();
    let factory = dll.class_factory(&MIC_MIXER_CLSID).unwrap();
    let effect: IAudioProcessingObject = unsafe { factory.CreateInstance(None) }.unwrap();
    unsafe {
        let properties = effect.GetRegistrationProperties().unwrap();
        assert_eq!((*properties).clsid, MIC_MIXER_CLSID);
        assert_ne!((*properties).Flags.0 & APO_FLAG_INPLACE.0, 0);
        CoTaskMemFree(Some(properties.cast()));
    }
}

#[test]
fn exported_factory_refuses_other_classes() {
    let dll = EffectDll::load();
    let other = GUID::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
    assert_eq!(
        dll.class_factory(&other).unwrap_err(),
        CLASS_E_CLASSNOTAVAILABLE
    );
}

#[test]
fn exported_factory_rejects_null_pointers() {
    let dll = EffectDll::load();
    let result = unsafe {
        (dll.get_class_object())(&MIC_MIXER_CLSID, &IClassFactory::IID, std::ptr::null_mut())
    };
    assert_eq!(result, E_POINTER);
}

#[test]
fn dll_asks_to_stay_loaded() {
    let dll = EffectDll::load();
    assert_eq!(
        unsafe { (dll.can_unload_now())() },
        windows::Win32::Foundation::S_FALSE
    );
}
