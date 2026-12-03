//! What installing the microphone effect changes, worked out without touching the
//! registry so it can be shown (`--dry-run`) and tested.

use serde::{Deserialize, Serialize};

pub const MIC_MIXER_FRIENDLY_NAME: &str = "SoundMixir Microphone Mixer";

/// `PKEY_FX_EndpointEffectClsid` and `PKEY_CompositeFX_EndpointEffectClsid` from
/// `audioenginebaseapo.h`: the single and list forms of a device's endpoint effect.
pub const LEGACY_ENDPOINT_EFFECT: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";
pub const COMPOSITE_ENDPOINT_EFFECTS: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15";
/// `PKEY_AudioEndpoint_Disable_SysFx` from `mmdeviceapi.h`: "disable all enhancements".
pub const DISABLE_SYSTEM_EFFECTS: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
/// Lets the audio engine load effects that aren't Microsoft-signed. Costs protected
/// (DRM) audio playback while set.
pub const DISABLE_PROTECTED_AUDIO: &str = "DisableProtectedAudioDG";

const NULL_CLSID: &str = "{00000000-0000-0000-0000-000000000000}";
const IID_AUDIO_PROCESSING_OBJECT: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";

pub fn mic_mixer_clsid() -> String {
    let id = mic_link::MIC_MIXER_CLSID;
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
        id >> 96,
        (id >> 80) & 0xFFFF,
        (id >> 64) & 0xFFFF,
        (id >> 48) & 0xFFFF,
        id & 0xFFFF_FFFF_FFFF
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegistryValue {
    Dword(u32),
    String(String),
    MultiString(Vec<String>),
}

/// One value under `HKEY_LOCAL_MACHINE`. `None` means the value is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueChange {
    pub key: String,
    pub name: String,
    pub value: Option<RegistryValue>,
}

/// Everything an install does under `HKEY_LOCAL_MACHINE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    /// Keys that belong to SoundMixir alone and are deleted whole on uninstall.
    pub owned_keys: Vec<String>,
    /// Every value written, in order. Values outside `owned_keys` are shared with
    /// Windows; uninstall puts back what was there before.
    pub changes: Vec<ValueChange>,
}

impl InstallPlan {
    pub fn is_owned(&self, change: &ValueChange) -> bool {
        self.owned_keys
            .iter()
            .any(|key| change.key.starts_with(key.as_str()))
    }
}

/// The `{guid}` part of a WASAPI capture endpoint id such as
/// `{0.0.1.00000000}.{b6d78711-025d-4493-aa2f-96ce924f7e5f}`.
pub fn capture_endpoint_guid(endpoint_id: &str) -> anyhow::Result<String> {
    let guid = endpoint_id
        .strip_prefix("{0.0.1.00000000}.")
        .filter(|guid| guid.len() == 38 && guid.starts_with('{') && guid.ends_with('}'))
        .ok_or_else(|| anyhow::anyhow!("{endpoint_id} is not a recording device id"))?;
    Ok(guid.to_ascii_lowercase())
}

pub fn endpoint_key(endpoint_guid: &str) -> String {
    format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture\{endpoint_guid}")
}

pub fn class_key() -> String {
    format!(r"SOFTWARE\Classes\CLSID\{}", mic_mixer_clsid())
}

pub fn apo_registration_key() -> String {
    format!(
        r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{}",
        mic_mixer_clsid()
    )
}

pub const AUDIO_POLICY_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Audio";

/// The device's effects as they stand, read from the registry.
#[derive(Debug, Clone, Default)]
pub struct EndpointEffects {
    pub composite: Option<Vec<String>>,
    pub legacy: Option<String>,
    pub enhancements_disabled: Option<u32>,
}

/// The device's endpoint effects with the mixer added after them, so vendor
/// processing (noise suppression, gain) keeps running on the voice first.
pub fn effects_with_mixer(current: &EndpointEffects) -> Vec<String> {
    let ours = mic_mixer_clsid();
    let mut effects = match (&current.composite, &current.legacy) {
        (Some(list), _) => list.clone(),
        (None, Some(single)) if !single.eq_ignore_ascii_case(NULL_CLSID) => vec![single.clone()],
        (None, _) => Vec::new(),
    };
    if !effects
        .iter()
        .any(|effect| effect.eq_ignore_ascii_case(&ours))
    {
        effects.push(ours);
    }
    effects
}

pub fn contains_mixer(effects: &[String]) -> bool {
    let ours = mic_mixer_clsid();
    effects
        .iter()
        .any(|effect| effect.eq_ignore_ascii_case(&ours))
}

pub fn plan_install(endpoint_guid: &str, current: &EndpointEffects, dll_path: &str) -> InstallPlan {
    let class = class_key();
    let registration = apo_registration_key();
    let endpoint = endpoint_key(endpoint_guid);
    let string = |text: &str| Some(RegistryValue::String(text.to_owned()));
    let dword = |number: u32| Some(RegistryValue::Dword(number));
    let set = |key: &str, name: &str, value| ValueChange {
        key: key.to_owned(),
        name: name.to_owned(),
        value,
    };

    let mut changes = vec![
        set(&class, "", string(MIC_MIXER_FRIENDLY_NAME)),
        set(&format!(r"{class}\InprocServer32"), "", string(dll_path)),
        set(
            &format!(r"{class}\InprocServer32"),
            "ThreadingModel",
            string("Both"),
        ),
        set(
            &registration,
            "FriendlyName",
            string(MIC_MIXER_FRIENDLY_NAME),
        ),
        set(&registration, "Copyright", string("SoundMixir")),
        set(&registration, "MajorVersion", dword(1)),
        set(&registration, "MinorVersion", dword(0)),
        set(&registration, "Flags", dword(0xF)),
        set(&registration, "MinInputConnections", dword(1)),
        set(&registration, "MaxInputConnections", dword(1)),
        set(&registration, "MinOutputConnections", dword(1)),
        set(&registration, "MaxOutputConnections", dword(1)),
        set(&registration, "MaxInstances", dword(u32::MAX)),
        set(&registration, "NumAPOInterfaces", dword(1)),
        set(
            &registration,
            "APOInterface0",
            string(IID_AUDIO_PROCESSING_OBJECT),
        ),
    ];

    changes.extend([
        set(
            &format!(r"{endpoint}\FxProperties"),
            COMPOSITE_ENDPOINT_EFFECTS,
            Some(RegistryValue::MultiString(effects_with_mixer(current))),
        ),
        set(AUDIO_POLICY_KEY, DISABLE_PROTECTED_AUDIO, dword(1)),
    ]);
    // With the single-effect value present, the audio engine uses it and ignores the
    // list (seen on a Logitech headset). Its effect is already first in the list, so
    // removing the single value keeps the vendor processing and adds the mixer.
    if current.legacy.is_some() {
        changes.push(set(
            &format!(r"{endpoint}\FxProperties"),
            LEGACY_ENDPOINT_EFFECT,
            None,
        ));
    }
    if current
        .enhancements_disabled
        .is_some_and(|disabled| disabled != 0)
    {
        changes.push(set(
            &format!(r"{endpoint}\Properties"),
            DISABLE_SYSTEM_EFFECTS,
            dword(0),
        ));
    }
    InstallPlan {
        owned_keys: vec![class, registration],
        changes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDPOINT_ID: &str = "{0.0.1.00000000}.{B6D78711-025D-4493-AA2F-96CE924F7E5F}";

    #[test]
    fn clsid_string_matches_the_shared_constant() {
        assert_eq!(mic_mixer_clsid(), "{3E392C06-B61E-40EE-88CC-EC68D621BFFE}");
    }

    #[test]
    fn endpoint_guid_is_taken_from_a_capture_id() {
        assert_eq!(
            capture_endpoint_guid(ENDPOINT_ID).unwrap(),
            "{b6d78711-025d-4493-aa2f-96ce924f7e5f}"
        );
    }

    #[test]
    fn playback_device_ids_are_rejected() {
        assert!(
            capture_endpoint_guid("{0.0.0.00000000}.{b6d78711-025d-4493-aa2f-96ce924f7e5f}")
                .is_err()
        );
    }

    #[test]
    fn malformed_capture_ids_are_rejected() {
        for endpoint_id in [
            "",
            "{0.0.1.00000000}.",
            "{0.0.1.00000000}.{b6d78711-025d-4493-aa2f}",
            "{0.0.1.00000000}.b6d78711-025d-4493-aa2f-96ce924f7e5f00",
        ] {
            assert!(
                capture_endpoint_guid(endpoint_id).is_err(),
                "{endpoint_id:?} was accepted"
            );
        }
    }

    #[test]
    fn only_soundmixirs_own_keys_count_as_owned() {
        let guid = capture_endpoint_guid(ENDPOINT_ID).unwrap();
        let plan = plan_install(&guid, &EndpointEffects::default(), r"C:\x.dll");
        let (owned, shared): (Vec<_>, Vec<_>) = plan
            .changes
            .iter()
            .partition(|change| plan.is_owned(change));
        assert!(
            owned
                .iter()
                .any(|change| change.key.ends_with("InprocServer32"))
        );
        let shared_names: Vec<&str> = shared.iter().map(|change| change.name.as_str()).collect();
        assert_eq!(
            shared_names,
            vec![COMPOSITE_ENDPOINT_EFFECTS, DISABLE_PROTECTED_AUDIO],
            "uninstall restores these rather than deleting them"
        );
    }

    #[test]
    fn existing_single_effect_is_kept_ahead_of_the_mixer() {
        let current = EndpointEffects {
            legacy: Some("{27384E53-9860-0AC3-9519-C60EBCAA2C71}".into()),
            ..Default::default()
        };
        assert_eq!(
            effects_with_mixer(&current),
            vec![
                "{27384E53-9860-0AC3-9519-C60EBCAA2C71}".to_owned(),
                mic_mixer_clsid()
            ]
        );
    }

    #[test]
    fn existing_effect_list_is_extended() {
        let current = EndpointEffects {
            composite: Some(vec!["{AB3B404A-B18F-4b4f-B91F-77F2DE95EB18}".into()]),
            legacy: Some("{11111111-1111-1111-1111-111111111111}".into()),
            ..Default::default()
        };
        assert_eq!(
            effects_with_mixer(&current),
            vec![
                "{AB3B404A-B18F-4b4f-B91F-77F2DE95EB18}".to_owned(),
                mic_mixer_clsid()
            ],
            "the list wins over the single value, and the mixer goes last"
        );
    }

    #[test]
    fn null_effect_is_not_carried_over() {
        let current = EndpointEffects {
            legacy: Some(NULL_CLSID.into()),
            ..Default::default()
        };
        assert_eq!(effects_with_mixer(&current), vec![mic_mixer_clsid()]);
    }

    #[test]
    fn installing_twice_does_not_duplicate_the_mixer() {
        let current = EndpointEffects {
            composite: Some(vec![mic_mixer_clsid().to_lowercase()]),
            ..Default::default()
        };
        assert_eq!(effects_with_mixer(&current).len(), 1);
    }

    #[test]
    fn single_effect_value_is_removed_once_carried_into_the_list() {
        let guid = capture_endpoint_guid(ENDPOINT_ID).unwrap();
        let vendor = "{27384E53-9860-0AC3-9519-C60EBCAA2C71}";
        let current = EndpointEffects {
            legacy: Some(vendor.into()),
            ..Default::default()
        };
        let plan = plan_install(&guid, &current, r"C:\x.dll");
        let removal = plan
            .changes
            .iter()
            .find(|change| change.name == LEGACY_ENDPOINT_EFFECT)
            .expect("the single value is removed");
        assert_eq!(removal.value, None);
        let list = plan
            .changes
            .iter()
            .find(|change| change.name == COMPOSITE_ENDPOINT_EFFECTS)
            .and_then(|change| change.value.clone());
        assert_eq!(
            list,
            Some(RegistryValue::MultiString(vec![
                vendor.into(),
                mic_mixer_clsid()
            ]))
        );

        let plan = plan_install(&guid, &EndpointEffects::default(), r"C:\x.dll");
        assert!(
            !plan
                .changes
                .iter()
                .any(|change| change.name == LEGACY_ENDPOINT_EFFECT)
        );
    }

    #[test]
    fn enhancements_are_switched_on_only_when_off() {
        let guid = capture_endpoint_guid(ENDPOINT_ID).unwrap();
        let switched_off = EndpointEffects {
            enhancements_disabled: Some(1),
            ..Default::default()
        };
        let plan = plan_install(&guid, &switched_off, r"C:\x.dll");
        let switch = plan
            .changes
            .iter()
            .find(|c| c.name == DISABLE_SYSTEM_EFFECTS)
            .expect("enhancements are switched back on");
        assert_eq!(switch.key, format!(r"{}\Properties", endpoint_key(&guid)));
        assert_eq!(switch.value, Some(RegistryValue::Dword(0)));

        let already_on = EndpointEffects {
            enhancements_disabled: Some(0),
            ..Default::default()
        };
        let plan = plan_install(&guid, &already_on, r"C:\x.dll");
        assert!(
            !plan
                .changes
                .iter()
                .any(|c| c.name == DISABLE_SYSTEM_EFFECTS)
        );

        let plan = plan_install(&guid, &EndpointEffects::default(), r"C:\x.dll");
        assert!(
            !plan
                .changes
                .iter()
                .any(|c| c.name == DISABLE_SYSTEM_EFFECTS)
        );
    }

    #[test]
    fn plan_registers_the_dll_and_allows_unsigned_effects() {
        let guid = capture_endpoint_guid(ENDPOINT_ID).unwrap();
        let plan = plan_install(&guid, &EndpointEffects::default(), r"C:\mixer.dll");
        assert_eq!(plan.owned_keys, vec![class_key(), apo_registration_key()]);
        assert!(plan.changes.iter().any(|change| {
            change.key.ends_with("InprocServer32")
                && change.value == Some(RegistryValue::String(r"C:\mixer.dll".into()))
        }));
        assert!(
            plan.changes
                .iter()
                .any(|change| change.name == DISABLE_PROTECTED_AUDIO)
        );
    }
}
