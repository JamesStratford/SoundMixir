//! What Windows has on record about the mic mixer, as plain text for a diagnostic
//! report. Reads only, needs no administrator rights, and never fails: anything it
//! can't read is reported as such, since an unreadable value is itself a clue.

use std::fmt::Write as _;
use std::path::Path;

use crate::install::{installed_dll_path, record_path};
use crate::plan::{
    self, AUDIO_POLICY_KEY, COMPOSITE_ENDPOINT_EFFECTS, DISABLE_PROTECTED_AUDIO,
    DISABLE_SYSTEM_EFFECTS, LEGACY_ENDPOINT_EFFECT, RegistryValue,
};
use crate::registry;

const WINDOWS_VERSION_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// The other effect slots an endpoint can list, so a report shows what the vendor runs.
const OTHER_EFFECT_VALUES: [(&str, &str); 8] = [
    (
        "pre-mix effect (legacy SFX)",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},0",
    ),
    (
        "post-mix effect (legacy MFX)",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},1",
    ),
    (
        "stream effect (SFX)",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},5",
    ),
    (
        "mode effect (MFX)",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},6",
    ),
    (
        "stream effects (composite SFX)",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},13",
    ),
    (
        "mode effects (composite MFX)",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14",
    ),
    (
        "endpoint effect modes",
        "{d3993a3f-99c2-4402-b5ec-a92a0367664b},7",
    ),
    (
        "user interface effect",
        "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},2",
    ),
];

/// `PKEY_Device_FriendlyName` and `PKEY_DeviceInterface_FriendlyName`.
const DEVICE_NAME: &str = "{a45c254e-df1c-4efd-8020-67d146a850e0},2";
const ADAPTER_NAME: &str = "{026e516e-b814-414b-83cd-856d6fef4822},2";

/// A report on Windows, the mic mixer's registration and, if given, one recording
/// device's effects.
pub fn describe_system(endpoint_id: Option<&str>) -> String {
    let mut report = String::new();
    let _ = writeln!(report, "Windows: {}", windows_version());
    let _ = writeln!(report);

    let _ = writeln!(report, "Mic mixer registration:");
    let class = plan::class_key();
    line(
        &mut report,
        "COM class",
        &read(&format!(r"{class}\InprocServer32"), ""),
    );
    line(
        &mut report,
        "APO registration",
        &key_state(&plan::apo_registration_key()),
    );
    line(&mut report, "effect DLL", &file_state(installed_dll_path()));
    line(
        &mut report,
        DISABLE_PROTECTED_AUDIO,
        &read(AUDIO_POLICY_KEY, DISABLE_PROTECTED_AUDIO),
    );
    let _ = writeln!(report);

    if let Some(endpoint_id) = endpoint_id {
        describe_endpoint(&mut report, endpoint_id);
        let _ = writeln!(report);
    }

    let _ = writeln!(report, "Install record:");
    match record_path() {
        Ok(path) => match std::fs::read_to_string(&path) {
            Ok(text) => report.push_str(text.trim_end()),
            Err(error) => {
                let _ = write!(report, "  none at {} ({error})", path.display());
            }
        },
        Err(error) => {
            let _ = write!(report, "  unknown location ({error:#})");
        }
    }
    report.push('\n');
    report
}

/// Where the effect writes its log inside the audio engine.
pub fn effect_log_path() -> Option<std::path::PathBuf> {
    record_path()
        .ok()
        .map(|path| path.with_file_name("logs").join("effect.log"))
}

fn describe_endpoint(report: &mut String, endpoint_id: &str) {
    let _ = writeln!(report, "Recording device {endpoint_id}:");
    let guid = match plan::capture_endpoint_guid(endpoint_id) {
        Ok(guid) => guid,
        Err(error) => {
            line(report, "id", &format!("{error:#}"));
            return;
        }
    };
    let endpoint = plan::endpoint_key(&guid);
    let properties = format!(r"{endpoint}\Properties");
    let effects = format!(r"{endpoint}\FxProperties");
    line(report, "name", &read(&properties, DEVICE_NAME));
    line(report, "adapter", &read(&properties, ADAPTER_NAME));
    line(report, "state", &read(&endpoint, "DeviceState"));
    line(
        report,
        "enhancements disabled",
        &read(&properties, DISABLE_SYSTEM_EFFECTS),
    );
    line(report, "effects key", &key_state(&effects));
    line(
        report,
        "endpoint effects (composite EFX)",
        &read(&effects, COMPOSITE_ENDPOINT_EFFECTS),
    );
    line(
        report,
        "endpoint effect (legacy EFX)",
        &read(&effects, LEGACY_ENDPOINT_EFFECT),
    );
    for (label, name) in OTHER_EFFECT_VALUES {
        line(report, label, &read(&effects, name));
    }
    let listed = match crate::install::read_endpoint_effects(&guid) {
        Ok(current) => current
            .composite
            .as_deref()
            .is_some_and(plan::contains_mixer),
        Err(_) => false,
    };
    line(
        report,
        "mic mixer listed",
        if listed { "yes" } else { "no" },
    );
}

fn windows_version() -> String {
    let text = |name: &str| match registry::read_value(WINDOWS_VERSION_KEY, name) {
        Ok(Some(RegistryValue::String(text))) => text,
        Ok(Some(RegistryValue::Dword(number))) => number.to_string(),
        _ => "?".into(),
    };
    format!(
        "{} {} (build {}.{})",
        text("ProductName"),
        text("DisplayVersion"),
        text("CurrentBuild"),
        text("UBR")
    )
}

fn line(report: &mut String, label: &str, value: &str) {
    let _ = writeln!(report, "  {label}: {value}");
}

fn read(key: &str, name: &str) -> String {
    describe_value(registry::read_value(key, name))
}

fn key_state(key: &str) -> String {
    match registry::key_exists(key) {
        Ok(true) => "present".into(),
        Ok(false) => "missing".into(),
        Err(error) => format!("unreadable ({error:#})"),
    }
}

fn file_state(path: anyhow::Result<std::path::PathBuf>) -> String {
    match path {
        Ok(path) => describe_file(&path),
        Err(error) => format!("unknown location ({error:#})"),
    }
}

fn describe_file(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(metadata) => format!("{} ({} bytes)", path.display(), metadata.len()),
        Err(error) => format!("{} missing ({error})", path.display()),
    }
}

/// A registry read as a report shows it.
pub(crate) fn describe_value(value: anyhow::Result<Option<RegistryValue>>) -> String {
    match value {
        Ok(None) => "not set".into(),
        Ok(Some(RegistryValue::Dword(number))) => number.to_string(),
        Ok(Some(RegistryValue::String(text))) => text,
        Ok(Some(RegistryValue::MultiString(parts))) => format!("[{}]", parts.join(", ")),
        Err(error) => format!("unreadable ({error:#})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_plainly() {
        assert_eq!(describe_value(Ok(None)), "not set");
        assert_eq!(describe_value(Ok(Some(RegistryValue::Dword(1)))), "1");
        assert_eq!(
            describe_value(Ok(Some(RegistryValue::MultiString(vec![
                "{A}".into(),
                "{B}".into()
            ])))),
            "[{A}, {B}]"
        );
        assert!(describe_value(Err(anyhow::anyhow!("access denied"))).contains("access denied"));
    }

    #[test]
    fn a_report_without_a_device_still_covers_windows_and_registration() {
        let report = describe_system(None);
        assert!(report.starts_with("Windows: "), "{report}");
        assert!(report.contains("Mic mixer registration:"), "{report}");
        assert!(report.contains("Install record:"), "{report}");
    }

    #[test]
    fn a_bad_device_id_is_reported_not_fatal() {
        let report = describe_system(Some("not a device"));
        assert!(report.contains("not a recording device id"), "{report}");
    }
}
