//! System-wide hotkeys. They act on [`LiveControls`] directly from the hotkey handler,
//! so they keep working while the window is minimised or hidden.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::audio::controls::LiveControls;
use crate::settings::HotkeyBindings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    /// Switches the source on or off air.
    ToggleSource,
    /// Puts the source on air only while the keys are held.
    PushToPlay,
    ToggleMicrophone,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 3] = [
        HotkeyAction::ToggleSource,
        HotkeyAction::PushToPlay,
        HotkeyAction::ToggleMicrophone,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HotkeyAction::ToggleSource => "Toggle source on air",
            HotkeyAction::PushToPlay => "Hold to play source",
            HotkeyAction::ToggleMicrophone => "Toggle microphone",
        }
    }

    pub fn binding(self, bindings: &HotkeyBindings) -> &str {
        match self {
            HotkeyAction::ToggleSource => &bindings.toggle_source,
            HotkeyAction::PushToPlay => &bindings.push_to_play,
            HotkeyAction::ToggleMicrophone => &bindings.toggle_microphone,
        }
    }

    pub fn binding_mut(self, bindings: &mut HotkeyBindings) -> &mut String {
        match self {
            HotkeyAction::ToggleSource => &mut bindings.toggle_source,
            HotkeyAction::PushToPlay => &mut bindings.push_to_play,
            HotkeyAction::ToggleMicrophone => &mut bindings.toggle_microphone,
        }
    }

    fn perform(self, state: HotKeyState, controls: &LiveControls) {
        match (self, state) {
            (HotkeyAction::ToggleSource, HotKeyState::Pressed) => controls.toggle_source_on_air(),
            (HotkeyAction::PushToPlay, HotKeyState::Pressed) => controls.set_source_on_air(true),
            (HotkeyAction::PushToPlay, HotKeyState::Released) => controls.set_source_on_air(false),
            (HotkeyAction::ToggleMicrophone, HotKeyState::Pressed) => {
                controls.toggle_microphone_on_air()
            }
            _ => {}
        }
    }
}

/// Registered hotkeys, keyed by the id that hotkey events carry.
type Registry = Arc<Mutex<HashMap<u32, (HotKey, HotkeyAction)>>>;

pub struct HotkeyService {
    manager: GlobalHotKeyManager,
    registry: Registry,
}

impl HotkeyService {
    /// Must be created on the GUI thread: Windows delivers hotkeys through that
    /// thread's message loop. `on_hotkey` runs after each action, e.g. to repaint.
    pub fn new(
        controls: Arc<LiveControls>,
        on_hotkey: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let manager = GlobalHotKeyManager::new().context("starting the hotkey service")?;
        let registry: Registry = Arc::default();
        let handler_registry = Arc::clone(&registry);
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let action = handler_registry
                .lock()
                .unwrap()
                .get(&event.id())
                .map(|(_, action)| *action);
            if let Some(action) = action {
                action.perform(event.state(), &controls);
                on_hotkey();
            }
        }));
        Ok(Self { manager, registry })
    }

    /// Binds `action` to `text` (e.g. `Ctrl+Shift+F9`), replacing its previous hotkey.
    /// Empty text unbinds it. On error the previous hotkey stays bound.
    pub fn bind(&self, action: HotkeyAction, text: &str) -> Result<()> {
        let new_hotkey = parse_binding(text)?;
        let mut registry = self.registry.lock().unwrap();
        if let Some(hotkey) = new_hotkey
            && let Some((_, other)) = registry.get(&hotkey.id())
            && *other != action
        {
            anyhow::bail!("already used by \"{}\"", other.label());
        }
        let previous = registry
            .iter()
            .find(|(_, (_, bound))| *bound == action)
            .map(|(id, (hotkey, _))| (*id, *hotkey));
        if let Some((id, hotkey)) = previous {
            self.manager
                .unregister(hotkey)
                .context("releasing the old hotkey")?;
            registry.remove(&id);
        }
        if let Some(hotkey) = new_hotkey {
            self.manager.register(hotkey).with_context(|| {
                format!("{text} could not be registered; another program may be using it")
            })?;
            registry.insert(hotkey.id(), (hotkey, action));
        }
        Ok(())
    }
}

fn parse_binding(text: &str) -> Result<Option<HotKey>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let hotkey = text
        .parse::<HotKey>()
        .with_context(|| format!("\"{text}\" is not a valid hotkey (try Ctrl+Shift+F9)"))?;
    Ok(Some(hotkey))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bindings_parse() {
        let bindings = HotkeyBindings::default();
        for action in HotkeyAction::ALL {
            assert!(parse_binding(action.binding(&bindings)).unwrap().is_some());
        }
    }

    #[test]
    fn empty_binding_means_unbound() {
        assert!(parse_binding("  ").unwrap().is_none());
    }

    #[test]
    fn nonsense_binding_is_an_error() {
        assert!(parse_binding("Ctrl+Banana").is_err());
    }

    #[test]
    fn push_to_play_follows_key_state() {
        let controls = LiveControls::new(1.0);
        HotkeyAction::PushToPlay.perform(HotKeyState::Pressed, &controls);
        assert!(controls.is_source_on_air());
        HotkeyAction::PushToPlay.perform(HotKeyState::Released, &controls);
        assert!(!controls.is_source_on_air());
    }

    #[test]
    fn microphone_toggle_flips_on_press() {
        let controls = LiveControls::new(1.0);
        HotkeyAction::ToggleMicrophone.perform(HotKeyState::Pressed, &controls);
        assert!(!controls.is_microphone_on_air());
        assert!(!controls.is_source_on_air(), "leaves the source alone");
    }

    #[test]
    fn each_action_edits_its_own_binding() {
        let mut bindings = HotkeyBindings::default();
        for action in HotkeyAction::ALL {
            *action.binding_mut(&mut bindings) = action.label().into();
        }
        for action in HotkeyAction::ALL {
            assert_eq!(action.binding(&bindings), action.label());
        }
    }

    #[test]
    fn toggles_ignore_key_release() {
        let controls = LiveControls::new(1.0);
        HotkeyAction::ToggleSource.perform(HotKeyState::Pressed, &controls);
        HotkeyAction::ToggleSource.perform(HotKeyState::Released, &controls);
        assert!(controls.is_source_on_air());
    }
}
