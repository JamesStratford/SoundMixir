//! Reading and writing `HKEY_LOCAL_MACHINE`.
//!
//! The audio device keys belong to the audio services and only allow administrators to
//! read them. Writes therefore use backup/restore semantics: an administrator holding
//! `SeRestorePrivilege` may write any key regardless of its access list, which avoids
//! taking ownership of, and permanently re-permissioning, Windows' own keys.

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, LUID, WIN32_ERROR};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_DWORD, REG_MULTI_SZ,
    REG_OPTION_BACKUP_RESTORE, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW,
    RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_core::{HSTRING, PCWSTR};

use crate::plan::RegistryValue;

struct OpenKey(HKEY);

impl Drop for OpenKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn check(status: WIN32_ERROR, action: impl FnOnce() -> String) -> Result<()> {
    if status == ERROR_SUCCESS {
        return Ok(());
    }
    Err(windows_core::Error::from_hresult(status.to_hresult())).with_context(action)
}

fn open_for_reading(key: &str) -> Result<Option<OpenKey>> {
    let mut handle = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            None,
            KEY_READ | KEY_WOW64_64KEY,
            &mut handle,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(status, || format!(r"opening HKLM\{key}"))?;
    Ok(Some(OpenKey(handle)))
}

pub fn key_exists(key: &str) -> Result<bool> {
    Ok(open_for_reading(key)?.is_some())
}

/// Reads a value; `None` if the key or value doesn't exist.
pub fn read_value(key: &str, name: &str) -> Result<Option<RegistryValue>> {
    let Some(open_key) = open_for_reading(key)? else {
        return Ok(None);
    };
    let name_wide = HSTRING::from(name);
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            open_key.0,
            &name_wide,
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(status, || format!(r"reading HKLM\{key}\{name}"))?;
    let mut data = vec![0u8; size as usize];
    let status = unsafe {
        RegQueryValueExW(
            open_key.0,
            &name_wide,
            None,
            Some(&mut value_type),
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    };
    check(status, || format!(r"reading HKLM\{key}\{name}"))?;
    data.truncate(size as usize);
    decode(value_type, &data)
        .with_context(|| format!(r"HKLM\{key}\{name} has an unexpected type"))
        .map(Some)
}

fn decode(value_type: REG_VALUE_TYPE, data: &[u8]) -> Result<RegistryValue> {
    let wide: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    match value_type {
        REG_DWORD if data.len() >= 4 => Ok(RegistryValue::Dword(u32::from_le_bytes([
            data[0], data[1], data[2], data[3],
        ]))),
        REG_SZ => {
            let text = wide.split(|unit| *unit == 0).next().unwrap_or_default();
            Ok(RegistryValue::String(String::from_utf16_lossy(text)))
        }
        REG_MULTI_SZ => Ok(RegistryValue::MultiString(
            wide.split(|unit| *unit == 0)
                .filter(|part| !part.is_empty())
                .map(String::from_utf16_lossy)
                .collect(),
        )),
        _ => bail!("registry type {}", value_type.0),
    }
}

fn encode(value: &RegistryValue) -> (REG_VALUE_TYPE, Vec<u8>) {
    let wide_bytes = |units: Vec<u16>| units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    match value {
        RegistryValue::Dword(number) => (REG_DWORD, number.to_le_bytes().to_vec()),
        RegistryValue::String(text) => {
            let mut units: Vec<u16> = text.encode_utf16().collect();
            units.push(0);
            (REG_SZ, wide_bytes(units))
        }
        RegistryValue::MultiString(parts) => {
            let mut units = Vec::new();
            for part in parts {
                units.extend(part.encode_utf16());
                units.push(0);
            }
            units.push(0);
            (REG_MULTI_SZ, wide_bytes(units))
        }
    }
}

fn open_for_writing(key: &str) -> Result<OpenKey> {
    let mut handle = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            None,
            PCWSTR::null(),
            REG_OPTION_BACKUP_RESTORE,
            KEY_WOW64_64KEY,
            None,
            &mut handle,
            None,
        )
    };
    check(status, || format!(r"opening HKLM\{key} for writing"))?;
    Ok(OpenKey(handle))
}

/// Writes or (with `None`) deletes a value. Needs [`enable_restore_privileges`].
pub fn write_value(key: &str, name: &str, value: Option<&RegistryValue>) -> Result<()> {
    let open_key = open_for_writing(key)?;
    let name_wide = HSTRING::from(name);
    let status = match value {
        Some(value) => {
            let (value_type, data) = encode(value);
            unsafe { RegSetValueExW(open_key.0, &name_wide, None, value_type, Some(&data)) }
        }
        None => match unsafe { RegDeleteValueW(open_key.0, &name_wide) } {
            ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
            other => other,
        },
    };
    check(status, || format!(r"writing HKLM\{key}\{name}"))
}

pub fn delete_key_tree(key: &str) -> Result<()> {
    let status = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(key)) };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    check(status, || format!(r"deleting HKLM\{key}"))
}

/// Turns on the backup and restore privileges an administrator holds but has off.
pub fn enable_restore_privileges() -> Result<()> {
    let mut token = HANDLE::default();
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .context("opening this process's access token")?;
    }
    for privilege in ["SeBackupPrivilege", "SeRestorePrivilege"] {
        let mut id = LUID::default();
        unsafe {
            LookupPrivilegeValueW(PCWSTR::null(), &HSTRING::from(privilege), &mut id)
                .with_context(|| format!("looking up {privilege}"))?;
        }
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: id,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        unsafe {
            AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None)
                .with_context(|| format!("enabling {privilege}"))?;
            if windows::Win32::Foundation::GetLastError()
                == windows::Win32::Foundation::ERROR_NOT_ALL_ASSIGNED
            {
                bail!("{privilege} is not available; run as administrator");
            }
        }
    }
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(token);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_encode_decode() {
        for value in [
            RegistryValue::Dword(0xDEAD_BEEF),
            RegistryValue::String("C:\\Program Files\\SoundMixir\\mixer.dll".into()),
            RegistryValue::MultiString(vec!["{A}".into(), "{B}".into()]),
        ] {
            let (value_type, data) = encode(&value);
            assert_eq!(decode(value_type, &data).unwrap(), value);
        }
    }

    #[test]
    fn reads_a_value_every_windows_install_has() {
        let value = read_value(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "ProductName",
        )
        .unwrap();
        assert!(matches!(value, Some(RegistryValue::String(name)) if name.contains("Windows")));
    }

    #[test]
    fn missing_values_and_keys_read_as_none() {
        assert_eq!(
            read_value(r"SOFTWARE\Microsoft", "NoSuchValueHere").unwrap(),
            None
        );
        assert_eq!(read_value(r"SOFTWARE\NoSuchKeyHere", "x").unwrap(), None);
    }
}
