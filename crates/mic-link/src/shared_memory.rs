//! The link as a named Windows shared-memory section.

use std::fmt;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, HLOCAL,
    INVALID_HANDLE_VALUE, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, FILE_MAP_WRITE,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::core::HSTRING;

use crate::{LinkLayout, LinkMemory};

/// Who may use the link: the audio engine (Local Service), the system and
/// administrators fully; interactively logged-on users may read and write, which is
/// what the SoundMixir app needs.
const LINK_ACCESS_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GRGW;;;IU)";

#[derive(Debug)]
pub enum LinkError {
    /// No effect has created the link: it isn't installed, or no app is using the mic.
    NotFound,
    /// The effect and the app come from different SoundMixir versions.
    Incompatible,
    Windows(windows::core::Error),
}

impl fmt::Display for LinkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::NotFound => write!(formatter, "the microphone effect is not running"),
            LinkError::Incompatible => write!(
                formatter,
                "the installed microphone effect is from a different SoundMixir version"
            ),
            LinkError::Windows(error) => write!(formatter, "shared memory error: {error}"),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<windows::core::Error> for LinkError {
    fn from(error: windows::core::Error) -> Self {
        LinkError::Windows(error)
    }
}

pub struct SharedLink {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// The view is plain shared memory accessed only through atomics.
unsafe impl Send for SharedLink {}
unsafe impl Sync for SharedLink {}

impl SharedLink {
    /// Creates the link, or opens it if another effect instance already did.
    /// Creating a `Global\` name needs the "create global objects" right, which the
    /// audio engine's service account has and ordinary programs don't.
    pub fn create(name: &str) -> Result<SharedLink, LinkError> {
        let size = LinkLayout::SIZE as u64;
        let mapping = with_link_security(|attributes| unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(attributes),
                PAGE_READWRITE,
                (size >> 32) as u32,
                size as u32,
                &HSTRING::from(name),
            )
        })?;
        let link = SharedLink::map(mapping, FILE_MAP_ALL_ACCESS.0)?;
        let layout = link.layout();
        if layout
            .header
            .magic
            .load(std::sync::atomic::Ordering::Acquire)
            == 0
        {
            layout.stamp();
        }
        if !layout.is_compatible() {
            return Err(LinkError::Incompatible);
        }
        Ok(link)
    }

    /// Opens the link an effect created. Used by the app.
    pub fn open(name: &str) -> Result<SharedLink, LinkError> {
        let access = FILE_MAP_READ.0 | FILE_MAP_WRITE.0;
        let mapping =
            unsafe { OpenFileMappingW(access, false, &HSTRING::from(name)) }.map_err(|error| {
                match error.code() == ERROR_FILE_NOT_FOUND.to_hresult() {
                    true => LinkError::NotFound,
                    false => LinkError::Windows(error),
                }
            })?;
        let link = SharedLink::map(mapping, access)?;
        if !link.layout().is_compatible() {
            return Err(LinkError::Incompatible);
        }
        Ok(link)
    }

    /// Whether `create` found an existing link rather than making one. Only meaningful
    /// straight after `create`.
    pub fn already_existed() -> bool {
        unsafe { GetLastError() == ERROR_ALREADY_EXISTS }
    }

    fn map(mapping: HANDLE, access: u32) -> Result<SharedLink, LinkError> {
        let view = unsafe {
            MapViewOfFile(
                mapping,
                windows::Win32::System::Memory::FILE_MAP(access),
                0,
                0,
                LinkLayout::SIZE,
            )
        };
        if view.Value.is_null() {
            let error = windows::core::Error::from_thread();
            unsafe {
                let _ = CloseHandle(mapping);
            }
            return Err(LinkError::Windows(error));
        }
        Ok(SharedLink { mapping, view })
    }
}

fn with_link_security<T>(
    create: impl FnOnce(*const SECURITY_ATTRIBUTES) -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(LINK_ACCESS_SDDL),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let result = create(&attributes);
    unsafe {
        LocalFree(Some(HLOCAL(descriptor.0)));
    }
    result
}

impl LinkMemory for SharedLink {
    fn layout(&self) -> &LinkLayout {
        unsafe { &*self.view.Value.cast::<LinkLayout>() }
    }
}

impl Drop for SharedLink {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.mapping);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LatencyWindow, LinkFormat, LinkReader, LinkWriter};

    fn unique_local_name() -> String {
        format!(
            r"Local\SoundMixirTest-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )
    }

    #[test]
    fn opening_a_missing_link_reports_not_found() {
        assert!(matches!(
            SharedLink::open(&unique_local_name()),
            Err(LinkError::NotFound)
        ));
    }

    #[test]
    fn a_link_from_another_version_is_refused() {
        let name = unique_local_name();
        let effect_side = SharedLink::create(&name).unwrap();
        effect_side
            .layout()
            .header
            .layout_version
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert!(matches!(
            SharedLink::open(&name),
            Err(LinkError::Incompatible)
        ));
    }

    #[test]
    fn audio_flows_from_an_opened_link_to_the_creator() {
        let name = unique_local_name();
        let effect_side = SharedLink::create(&name).unwrap();
        let format = LinkFormat {
            sample_rate: 48_000,
            channels: 1,
        };
        effect_side.layout().publish_microphone_format(format);

        let app_side = SharedLink::open(&name).unwrap();
        assert_eq!(app_side.layout().microphone_format(), Some(format));
        let writer = LinkWriter::start(&app_side, format);
        let mut reader = LinkReader::new(LatencyWindow {
            target_frames: 2,
            max_frames: 8,
        });
        let mut microphone = [0.0_f32; 2];
        reader.mix_into(&effect_side, &mut microphone, format);
        writer.write(&app_side, &[0.5, 0.25]);
        reader.mix_into(&effect_side, &mut microphone, format);
        assert_eq!(microphone, [0.5, 0.25]);
    }
}
