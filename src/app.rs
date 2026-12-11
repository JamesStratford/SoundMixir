//! The SoundMixir window.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::application_catalog::{ApplicationCatalog, ApplicationChoice, SearchQuery};
use crate::audio::controls::{AtomicF32, LevelMeters, LiveControls};
use crate::audio::devices::{AudioEndpoint, EndpointList, list_endpoints};
use crate::audio::engine::{AudioEngine, EffectConnection, EngineConfig, EngineStatus};
use crate::audio::probe::{ProbeOutcome, probe_effect};
use crate::audio::scope::Scope;
use crate::audio::sources::SoundSource;
use crate::diagnostics::{self, ReportInputs};
use crate::hotkeys::{HotkeyAction, HotkeyService};
use crate::settings::{Settings, ThemeChoice};
use crate::theme::{self, Palette, icon};
use crate::tray::{Tray, TrayRequest};
use crate::visualizer::{SourceVisualizer, VisualizerLook};
use crate::widgets::{self, CalloutKind, OnAirLook};

/// How far a meter falls per frame, so peaks stay visible long enough to read.
const METER_DECAY: f32 = 0.85;
const METER_REFRESH: Duration = Duration::from_millis(33);
/// How often to retry a source that isn't running, and to check a running one hasn't
/// restarted under a new process.
const ENGINE_CHECK: Duration = Duration::from_secs(2);
/// The window's fixed width. Its height follows what it shows.
pub const WINDOW_WIDTH: f32 = 560.0;
const PAGE_MARGIN: f32 = 18.0;
const LIVE_BUTTON_WIDTH: f32 = 190.0;
const SETTINGS_WIDTH: f32 = 400.0;
const CARD_GAP: f32 = 10.0;
const APP_ICON_SIZE: f32 = 16.0;
const SOURCE_MODAL_WIDTH: f32 = 460.0;
/// How much of the window the source modal needs besides its list: margins, title and
/// search box.
const SOURCE_MODAL_CHROME: f32 = 190.0;
const SOURCE_LIST_MIN_HEIGHT: f32 = 160.0;
const HOTKEY_FIELD_WIDTH: f32 = 170.0;
const VOLUME_FIELD_WIDTH: f32 = 64.0;
const DRM_WARNING: &str = "Installing turns off Windows' protected-audio path, so some DRM video \
     (e.g. Netflix in Edge) may play silently until you uninstall.";

/// Whether the audio effect that mixes SoundMixir into the real microphone is in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicMixerStatus {
    NotInstalled,
    /// Installed, but no app is recording from the microphone yet, or the source isn't
    /// running.
    Waiting,
    Active,
    /// Install or uninstall is running.
    Working,
    /// Checking that Windows runs the effect on the microphone.
    Checking,
    /// Installed, but the last check found the effect doesn't run on this microphone.
    NotWorking,
}

impl MicMixerStatus {
    fn describe(self) -> &'static str {
        match self {
            MicMixerStatus::NotInstalled => "not installed on this microphone",
            MicMixerStatus::Waiting => "installed, waiting for an app to use the mic",
            MicMixerStatus::Active => "mixing into the mic",
            MicMixerStatus::Working => "installing or uninstalling",
            MicMixerStatus::Checking => "checking",
            MicMixerStatus::NotWorking => "installed, but not running on this microphone",
        }
    }
}

/// An install or uninstall running on a background thread.
struct PendingSetup {
    result: Receiver<anyhow::Result<String>>,
    /// The microphone being installed on; `None` for an uninstall.
    installing_on: Option<String>,
}

/// A check that Windows runs the effect on a microphone, and its result once known.
struct MixerCheck {
    microphone: String,
    pending: Option<Receiver<ProbeOutcome>>,
    outcome: Option<ProbeOutcome>,
}

pub struct SoundMixirApp {
    settings: Settings,
    saved_settings: Settings,
    engine: AudioEngine,
    running_config: Option<EngineConfig>,
    /// Why the engine isn't streaming, e.g. the source app isn't running yet.
    engine_problem: Option<String>,
    last_engine_check: Option<Instant>,
    controls: Arc<LiveControls>,
    meters: Arc<LevelMeters>,
    scope: Arc<Scope>,
    visualizer: SourceVisualizer,
    displayed_levels: DisplayedLevels,
    hotkeys: Option<HotkeyService>,
    hotkey_drafts: HashMap<HotkeyAction, String>,
    hotkey_errors: HashMap<HotkeyAction, String>,
    tray: Option<Tray>,
    /// Whether the current minimize has already been turned into a hide.
    hid_minimized_window: bool,
    /// Set by the tray's Quit, so the close it sends isn't turned into a hide.
    quitting: bool,
    endpoints: EndpointList,
    applications: ApplicationCatalog,
    source_search: String,
    source_picker_open: bool,
    /// Set when the source picker opens, so typing goes straight into its search box.
    source_search_needs_focus: bool,
    notice: Option<String>,
    mixer_installed_on: Option<String>,
    checked_microphone: Option<Option<String>>,
    pending_setup: Option<PendingSetup>,
    mixer_check: Option<MixerCheck>,
    /// Where the last diagnostic report was saved, or why it couldn't be.
    report_result: Option<Result<std::path::PathBuf, String>>,
    mark: Option<egui::TextureHandle>,
    settings_open: bool,
    /// The window height last asked for, so the resize is sent once per change.
    fitted_height: Option<f32>,
}

#[derive(Default)]
struct DisplayedLevels {
    source: f32,
    output: f32,
}

impl DisplayedLevels {
    fn update(&mut self, meters: &LevelMeters) {
        let follow = |shown: &mut f32, meter: &AtomicF32| {
            *shown = (*shown * METER_DECAY).max(meter.take());
        };
        follow(&mut self.source, &meters.source);
        follow(&mut self.output, &meters.output);
    }
}

/// What [`SoundMixirApp::new`] needs from `main`.
pub struct AppStartup {
    pub settings: Settings,
    pub settings_error: Option<String>,
}

impl SoundMixirApp {
    pub fn new(creation: &eframe::CreationContext<'_>, startup: AppStartup) -> Self {
        let settings = startup.settings;
        let controls = Arc::new(LiveControls::new(settings.source_gain));
        let meters = Arc::new(LevelMeters::default());
        let scope = Arc::new(Scope::default());
        let repaint_context = creation.egui_ctx.clone();
        let mut notice = startup.settings_error;
        let hotkeys = HotkeyService::new(Arc::clone(&controls), move || {
            repaint_context.request_repaint()
        })
        .map_err(|error| notice = Some(format!("Hotkeys unavailable: {error:#}")))
        .ok();
        let tray = Tray::new(Arc::clone(&controls), creation.egui_ctx.clone())
            .map_err(|error| notice = Some(format!("Tray icon unavailable: {error:#}")))
            .ok();

        let mut app = Self {
            saved_settings: settings.clone(),
            engine: AudioEngine::new(
                Arc::clone(&controls),
                Arc::clone(&meters),
                Arc::clone(&scope),
            ),
            running_config: None,
            engine_problem: None,
            last_engine_check: None,
            controls,
            meters,
            scope,
            visualizer: SourceVisualizer::default(),
            displayed_levels: DisplayedLevels::default(),
            hotkeys,
            hotkey_drafts: HashMap::new(),
            hotkey_errors: HashMap::new(),
            tray,
            hid_minimized_window: false,
            quitting: false,
            endpoints: EndpointList::default(),
            applications: ApplicationCatalog::default(),
            source_search: String::new(),
            source_picker_open: false,
            source_search_needs_focus: false,
            notice,
            mixer_installed_on: None,
            checked_microphone: None,
            pending_setup: None,
            mixer_check: None,
            report_result: None,
            mark: load_mark(&creation.egui_ctx),
            settings_open: false,
            fitted_height: None,
            settings,
        };
        theme::install(&creation.egui_ctx);
        creation.egui_ctx.set_theme(app.settings.theme);
        app.refresh_devices_and_applications(&creation.egui_ctx);
        app.register_saved_hotkeys();
        app
    }

    fn refresh_devices_and_applications(&mut self, context: &egui::Context) {
        match list_endpoints() {
            Ok(endpoints) => self.endpoints = endpoints,
            Err(error) => self.notice = Some(format!("Could not list audio devices: {error:#}")),
        }
        if let Err(error) = self.applications.refresh(context) {
            self.notice = Some(format!("Could not list applications: {error:#}"));
        }
        self.choose_default_microphone();
        self.checked_microphone = None;
    }

    /// First run convenience: Windows' default recording device is the one apps set to
    /// "Default" record from, so it is almost certainly the one to mix into.
    fn choose_default_microphone(&mut self) {
        if self.settings.microphone_device_id.is_none() {
            self.settings.microphone_device_id = self.endpoints.suggested_microphone_id();
        }
    }

    /// Reads from the registry whether the effect is on the chosen microphone. Only when
    /// the choice changed (or after setup ran), since it touches the registry.
    fn check_mixer_installation(&mut self) {
        let microphone = self.settings.microphone_device_id.clone();
        if self.checked_microphone.as_ref() == Some(&microphone) {
            return;
        }
        self.checked_microphone = Some(microphone.clone());
        self.mixer_installed_on = None;
        let Some(microphone) = microphone else {
            return;
        };
        match mic_setup::installation_state(&microphone) {
            Ok(mic_setup::InstallState::Installed) => self.mixer_installed_on = Some(microphone),
            Ok(mic_setup::InstallState::NotInstalled) => {}
            Err(error) => log::warn!("could not check the mic mixer: {error:#}"),
        }
    }

    fn mic_mixer_status(&self) -> MicMixerStatus {
        if self.pending_setup.is_some() {
            return MicMixerStatus::Working;
        }
        if self.mixer_installed_on.is_none() {
            return MicMixerStatus::NotInstalled;
        }
        if self.engine.effect_connection() == EffectConnection::Mixing {
            return MicMixerStatus::Active;
        }
        match self.current_mixer_check() {
            Some(check) if check.pending.is_some() => MicMixerStatus::Checking,
            Some(MixerCheck {
                outcome: Some(ProbeOutcome::NotLoaded | ProbeOutcome::MicUnavailable(_)),
                ..
            }) => MicMixerStatus::NotWorking,
            _ => MicMixerStatus::Waiting,
        }
    }

    /// The last check, if it was of the microphone chosen now.
    fn current_mixer_check(&self) -> Option<&MixerCheck> {
        let microphone = self.settings.microphone_device_id.as_deref()?;
        self.mixer_check
            .as_ref()
            .filter(|check| check.microphone.eq_ignore_ascii_case(microphone))
    }

    /// Records from the chosen mic for a moment to see whether Windows runs the effect.
    fn start_mixer_check(&mut self) {
        let Some(microphone) = self.settings.microphone_device_id.clone() else {
            return;
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let probed = microphone.clone();
        std::thread::spawn(move || {
            let _ = sender.send(probe_effect(&probed));
        });
        self.mixer_check = Some(MixerCheck {
            microphone,
            pending: Some(receiver),
            outcome: None,
        });
    }

    fn poll_mixer_check(&mut self) {
        let Some(check) = &mut self.mixer_check else {
            return;
        };
        let Some(pending) = &check.pending else {
            return;
        };
        match pending.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(outcome) => {
                check.outcome = Some(outcome);
                check.pending = None;
            }
            Err(TryRecvError::Disconnected) => {
                check.outcome = Some(ProbeOutcome::MicUnavailable("the check stopped".into()));
                check.pending = None;
            }
        }
    }

    fn save_diagnostic_report(&mut self) {
        let status = self.mic_mixer_status();
        let check = self
            .current_mixer_check()
            .and_then(|check| check.outcome.as_ref());
        let report = diagnostics::build_report(&ReportInputs {
            endpoints: &self.endpoints,
            microphone_id: self.settings.microphone_device_id.as_deref(),
            source: self.source_label(),
            mixer_status: status.describe().to_owned(),
            last_check: check,
        });
        self.report_result = Some(match diagnostics::save_report(&report) {
            Ok(path) => {
                diagnostics::show_in_explorer(&path);
                Ok(path)
            }
            Err(error) => Err(format!("{error:#}")),
        });
    }

    fn register_saved_hotkeys(&mut self) {
        for action in HotkeyAction::ALL {
            let binding = action.binding(&self.settings.hotkeys).to_owned();
            self.hotkey_drafts.insert(action, binding.clone());
            self.apply_hotkey(action, &binding);
        }
    }

    fn apply_hotkey(&mut self, action: HotkeyAction, binding: &str) {
        let Some(hotkeys) = &self.hotkeys else {
            return;
        };
        match hotkeys.bind(action, binding) {
            Ok(()) => {
                *action.binding_mut(&mut self.settings.hotkeys) = binding.trim().to_owned();
                self.hotkey_errors.remove(&action);
            }
            Err(error) => {
                self.hotkey_errors.insert(action, format!("{error:#}"));
            }
        }
    }

    fn engine_config(&self) -> EngineConfig {
        EngineConfig {
            source: self.settings.source.clone(),
        }
    }

    fn start_engine(&mut self) {
        let config = self.engine_config();
        match self.engine.start(&config) {
            Ok(()) => {
                self.running_config = Some(config);
                self.engine_problem = None;
            }
            Err(error) => {
                self.running_config = None;
                self.engine_problem = Some(format!("{error:#}"));
            }
        }
    }

    fn stop_engine(&mut self) {
        self.engine.stop();
        self.running_config = None;
    }

    /// There is no Start button: the engine runs whenever a source is chosen, so ON AIR
    /// is the only thing to press. It follows a change of source at once, and every
    /// [`ENGINE_CHECK`] retries a source that isn't running or re-attaches to one that
    /// restarted.
    fn keep_engine_running(&mut self) {
        if self.pending_setup.is_some() {
            return;
        }
        if !self.is_source_chosen() {
            self.stop_engine();
            self.engine_problem = None;
            return;
        }
        let config = self.engine_config();
        if let Some(running) = &self.running_config
            && *running != config
        {
            self.start_engine();
            return;
        }
        if self
            .last_engine_check
            .is_some_and(|checked| checked.elapsed() < ENGINE_CHECK)
        {
            return;
        }
        self.last_engine_check = Some(Instant::now());
        if self.running_config.is_none() || self.engine.is_capturing_stale_process(&config) {
            self.start_engine();
        }
    }

    fn is_source_chosen(&self) -> bool {
        match &self.settings.source {
            SoundSource::Application { executable } => !executable.is_empty(),
            SoundSource::DeviceLoopback { device_id } => !device_id.is_empty(),
        }
    }

    fn sync_live_controls(&self) {
        self.controls.source_gain.store(self.settings.source_gain);
    }

    fn save_settings_if_changed(&mut self) {
        if self.settings == self.saved_settings {
            return;
        }
        match self.settings.save() {
            Ok(()) => self.saved_settings = self.settings.clone(),
            Err(error) => self.notice = Some(format!("{error:#}")),
        }
    }

    fn install_mic_mixer(&mut self) {
        let Some(microphone) = self.settings.microphone_device_id.clone() else {
            self.notice = Some("Choose the microphone to mix into first.".into());
            return;
        };
        let arguments = vec!["install".into(), "--endpoint".into(), microphone.clone()];
        self.run_setup(arguments, Some(microphone));
    }

    fn uninstall_mic_mixer(&mut self) {
        self.mixer_check = None;
        self.run_setup(vec!["uninstall".into()], None);
    }

    /// Runs the setup tool elevated on a background thread. Setup restarts the Windows
    /// audio service, so streaming stops for the duration and resumes after.
    fn run_setup(&mut self, arguments: Vec<String>, installing_on: Option<String>) {
        log::info!("running mic setup: {}", arguments.join(" "));
        self.stop_engine();
        let (sender, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
            let _ = sender.send(mic_setup::run_setup_elevated(&arguments));
        });
        self.pending_setup = Some(PendingSetup {
            result,
            installing_on,
        });
    }

    fn poll_setup(&mut self) {
        let Some(pending) = &self.pending_setup else {
            return;
        };
        let outcome = match pending.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(outcome) => outcome,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("setup stopped unexpectedly")),
        };
        let installed_on = pending.installing_on.clone();
        self.pending_setup = None;
        match &outcome {
            Ok(message) => log::info!("mic setup finished: {message}"),
            Err(error) => log::error!("mic setup failed: {error:#}"),
        }
        self.notice = outcome.as_ref().err().map(|error| format!("{error:#}"));
        self.checked_microphone = None;
        // Installing only registers the effect; check straight away that Windows runs it.
        if outcome.is_ok() && installed_on.is_some() {
            self.start_mixer_check();
        }
    }

    fn handle_tray_requests(&mut self, context: &egui::Context) {
        let Some(tray) = &self.tray else {
            return;
        };
        while let Some(request) = tray.next_request() {
            match request {
                TrayRequest::ShowWindow => show_window(context),
                TrayRequest::Quit => {
                    self.quitting = true;
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Minimizing or closing hides the window instead, so SoundMixir keeps streaming with
    /// only the tray icon and hotkeys showing.
    fn hide_to_tray_when_minimized_or_closed(&mut self, context: &egui::Context) {
        if !self.settings.hide_to_tray || self.tray.is_none() {
            return;
        }
        let (close_requested, minimized) = context.input(|input| {
            let viewport = input.viewport();
            (viewport.close_requested(), viewport.minimized == Some(true))
        });
        if close_requested && !self.quitting {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide_window(context);
        }
        if minimized && !self.hid_minimized_window {
            hide_window(context);
        }
        self.hid_minimized_window = minimized;
    }

    fn poll_engine_status(&mut self) -> EngineStatus {
        let status = self.engine.status();
        if let EngineStatus::Failed(message) = &status {
            self.running_config = None;
            self.engine_problem = Some(message.clone());
        }
        status
    }
}

impl eframe::App for SoundMixirApp {
    /// Runs while the window is minimized or hidden too, unlike `ui`, so the tray can
    /// still bring it back.
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_tray_requests(context);
        self.hide_to_tray_when_minimized_or_closed(context);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_setup();
        self.poll_mixer_check();
        self.check_mixer_installation();
        let status = self.poll_engine_status();
        self.displayed_levels.update(&self.meters);

        let page = egui::Frame::central_panel(ui.style()).inner_margin(PAGE_MARGIN);
        let content_height = egui::CentralPanel::default()
            .frame(page)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    self.header_ui(ui, &status);
                    self.notices_ui(ui, &status);
                    ui.add_space(CARD_GAP);
                    widgets::card(ui, |ui| self.source_ui(ui));
                    ui.add_space(CARD_GAP);
                    widgets::card(ui, |ui| self.microphone_ui(ui));
                    ui.add_space(CARD_GAP);
                    widgets::card(ui, |ui| self.live_ui(ui, &status));
                })
                .response
                .rect
                .height()
            })
            .inner;
        self.fit_window_to(ui.ctx(), content_height + 2.0 * PAGE_MARGIN);
        self.settings_modal(ui);
        self.source_picker_modal(ui);

        self.sync_live_controls();
        self.keep_engine_running();
        self.save_settings_if_changed();
        let checking = self
            .mixer_check
            .as_ref()
            .is_some_and(|check| check.pending.is_some());
        if status == EngineStatus::Running || self.pending_setup.is_some() || checking {
            ui.ctx().request_repaint_after(METER_REFRESH);
        } else if self.is_source_chosen() {
            ui.ctx().request_repaint_after(ENGINE_CHECK);
        }
    }
}

impl SoundMixirApp {
    fn header_ui(&mut self, ui: &mut egui::Ui, status: &EngineStatus) {
        ui.horizontal(|ui| {
            widgets::brand_header(ui, self.mark.as_ref());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::quiet_icon_button(ui, icon::SETTINGS)
                    .on_hover_text("Settings")
                    .clicked()
                {
                    self.settings_open = true;
                }
                self.theme_button(ui);
                let palette = Palette::of(ui);
                let (color, text) = if *status == EngineStatus::Running {
                    (palette.live, "Capturing")
                } else if self.is_source_chosen() {
                    (palette.waiting, "Waiting")
                } else {
                    (palette.weak_text, "No source")
                };
                widgets::status_pill(ui, color, text);
            });
        });
    }

    fn notices_ui(&self, ui: &mut egui::Ui, status: &EngineStatus) {
        let running = *status == EngineStatus::Running;
        if let Some(problem) = self.engine_problem.as_ref().filter(|_| !running) {
            ui.add_space(CARD_GAP);
            widgets::callout(ui, CalloutKind::Warning, problem);
        }
        if let Some(notice) = &self.notice {
            ui.add_space(CARD_GAP);
            widgets::callout(ui, CalloutKind::Error, notice);
        }
    }

    /// Steps through Follow Windows, Light and Dark; the icon shows the current choice.
    fn theme_button(&mut self, ui: &mut egui::Ui) {
        let current = self.settings.theme;
        let next = current.next();
        let glyph = match current {
            ThemeChoice::System => icon::MONITOR,
            ThemeChoice::Light => icon::SUN,
            ThemeChoice::Dark => icon::MOON,
        };
        let hint = format!("Theme: {} (click for {})", current.label(), next.label());
        if widgets::quiet_icon_button(ui, glyph)
            .on_hover_text(hint)
            .clicked()
        {
            self.settings.theme = next;
            ui.ctx().set_theme(next);
        }
    }

    /// The LIVE button with the visualizer beside it: the bottom of the window, where the
    /// hand goes mid-conversation.
    fn live_ui(&mut self, ui: &mut egui::Ui, status: &EngineStatus) {
        let on_air = self.controls.is_source_on_air();
        let capturing = *status == EngineStatus::Running;
        let shortcut = &self.settings.hotkeys.toggle_source;
        let caption = match (on_air, shortcut.is_empty()) {
            (true, true) => "Click to stop".to_owned(),
            (true, false) => format!("{shortcut} to stop"),
            (false, true) => "Click to go live".to_owned(),
            (false, false) => format!("{shortcut} to go live"),
        };
        let look = OnAirLook {
            on_air,
            capturing,
            caption: &caption,
        };
        let idle_message = if capturing {
            None
        } else if self.is_source_chosen() {
            Some("Waiting for the source…")
        } else {
            Some("Choose a source above")
        };
        ui.horizontal(|ui| {
            let button_size = egui::vec2(LIVE_BUTTON_WIDTH, widgets::LIVE_ROW_HEIGHT);
            let clicked = ui
                .allocate_ui(button_size, |ui| widgets::on_air_button(ui, &look))
                .inner
                .on_hover_text("Send the source to your mic, so apps using it hear it")
                .clicked();
            if clicked {
                self.controls.toggle_source_on_air();
            }
            let look = VisualizerLook {
                on_air,
                idle_message,
            };
            self.visualizer.show(ui, &self.scope.snapshot(), &look);
        });
    }

    /// The window has no maximize or resize: it is always exactly as tall as what it
    /// shows, which changes with the mic mixer's state and any notices.
    fn fit_window_to(&mut self, context: &egui::Context, height: f32) {
        if self
            .fitted_height
            .is_some_and(|fitted| (fitted - height).abs() < 0.5)
        {
            return;
        }
        self.fitted_height = Some(height);
        let size = egui::vec2(WINDOW_WIDTH, height);
        context.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    }

    fn source_ui(&mut self, ui: &mut egui::Ui) {
        let mut refresh = false;
        widgets::card_title(ui, "Source", |ui| {
            refresh = widgets::quiet_icon_button(ui, icon::REFRESH)
                .on_hover_text("Refresh apps and devices")
                .clicked();
        });
        if refresh {
            self.refresh_devices_and_applications(ui.ctx());
        }
        self.source_picker(ui);
        ui.add_space(2.0);
        self.volume_ui(ui);
    }

    /// The source's volume, with its level meter tucked under the slider.
    fn volume_ui(&mut self, ui: &mut egui::Ui) {
        let weak = Palette::of(ui).weak_text;
        let gain = &mut self.settings.source_gain;
        let level = self.displayed_levels.source;
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::VOLUME).color(weak))
                .on_hover_text("Source volume");
            // Right to left, so the slider takes whatever the percentage leaves.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let percent = egui::DragValue::new(gain)
                    .range(0.0..=2.0)
                    .speed(0.01)
                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0))
                    .custom_parser(|text| {
                        let number: f64 = text.trim_end_matches('%').trim().parse().ok()?;
                        Some(number / 100.0)
                    });
                let percent_size = [VOLUME_FIELD_WIDTH, ui.spacing().interact_size.y];
                ui.add_sized(percent_size, percent)
                    .on_hover_text("Source volume: drag or type");
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.spacing_mut().slider_width = ui.available_width();
                    ui.add(egui::Slider::new(gain, 0.0..=2.0).show_value(false))
                        .on_hover_text("Source volume");
                    widgets::level_meter(ui, level);
                });
            });
        });
    }

    fn microphone_ui(&mut self, ui: &mut egui::Ui) {
        let status = self.mic_mixer_status();
        widgets::card_title(ui, "Microphone", |ui| {
            let palette = Palette::of(ui);
            let (color, text) = match status {
                MicMixerStatus::NotInstalled => (palette.weak_text, "Not set up"),
                MicMixerStatus::Waiting => (palette.waiting, "Ready"),
                MicMixerStatus::Active => (palette.live, "Mixing"),
                MicMixerStatus::Working => (palette.waiting, "Setting up…"),
                MicMixerStatus::Checking => (palette.waiting, "Checking…"),
                MicMixerStatus::NotWorking => (palette.error, "Not working"),
            };
            let hint = match status {
                MicMixerStatus::NotInstalled => "The mic mixer isn't installed on this microphone",
                MicMixerStatus::Waiting => "Installed: waiting for an app to use the mic",
                MicMixerStatus::Active => "Mixing the source into the mic",
                MicMixerStatus::Working => "Audio pauses briefly while Windows sets it up",
                MicMixerStatus::Checking => {
                    "Recording from the mic briefly to check the mixer runs"
                }
                MicMixerStatus::NotWorking => "Windows isn't running the mic mixer on this mic",
            };
            widgets::status_pill(ui, color, text).on_hover_text(hint);
        });
        self.microphone_picker(ui);
        self.default_device_hint_ui(ui);
        self.mic_mixer_ui(ui, status);
    }

    /// Apps set to "Default" don't record from the chosen mic: say which one they use.
    fn default_device_hint_ui(&self, ui: &mut egui::Ui) {
        let Some(chosen) = self.settings.microphone_device_id.as_deref() else {
            return;
        };
        if let Some(hint) = self.endpoints.default_device_hint(chosen) {
            ui.add_space(4.0);
            let color = Palette::of(ui).waiting;
            ui.label(RichText::new(hint).small().color(color));
        }
    }

    /// Why the effect isn't running, and what to try.
    fn not_working_ui(&mut self, ui: &mut egui::Ui) {
        let reason = match self
            .current_mixer_check()
            .and_then(|check| check.outcome.as_ref())
        {
            Some(ProbeOutcome::MicUnavailable(reason)) => {
                format!("SoundMixir couldn't record from this mic: {reason}")
            }
            _ => "Windows didn't run the mic mixer when this mic was recorded. Try: \
                  restart the PC; check Settings > System > Sound > this mic > Audio \
                  enhancements isn't Off; or pick the mic your chat app records from. If it \
                  still fails, save a diagnostic report and send it to the developer."
                .to_owned(),
        };
        ui.add_space(4.0);
        widgets::callout(ui, CalloutKind::Warning, &reason);
    }

    fn report_result_ui(&self, ui: &mut egui::Ui) {
        let palette = Palette::of(ui);
        match &self.report_result {
            Some(Ok(path)) => {
                ui.label(
                    RichText::new(format!("Report saved to {}", path.display()))
                        .small()
                        .color(palette.weak_text),
                );
            }
            Some(Err(error)) => {
                ui.label(
                    RichText::new(format!("Could not save the report: {error}"))
                        .small()
                        .color(palette.error),
                );
            }
            None => {}
        }
    }

    /// One-time setup of the effect that mixes SoundMixir into the real microphone.
    fn mic_mixer_ui(&mut self, ui: &mut egui::Ui, status: MicMixerStatus) {
        let weak = Palette::of(ui).weak_text;
        match status {
            MicMixerStatus::NotInstalled => {
                ui.add_space(4.0);
                ui.label("Install the mic mixer once so apps hear SoundMixir through this mic.");
                let install = egui::Button::new(
                    RichText::new(format!("{}  Install mic mixer", icon::SHIELD))
                        .color(egui::Color32::WHITE),
                )
                .fill(theme::MIX_VIOLET);
                if ui
                    .add(install)
                    .on_hover_text("One-time setup; Windows will ask for admin rights")
                    .clicked()
                {
                    self.install_mic_mixer();
                }
                ui.label(RichText::new(DRM_WARNING).small().color(weak));
            }
            MicMixerStatus::Working | MicMixerStatus::Checking => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let message = if status == MicMixerStatus::Working {
                        "Setting up… audio pauses briefly"
                    } else {
                        "Checking that Windows runs the mic mixer…"
                    };
                    ui.label(RichText::new(message).small().color(weak));
                });
            }
            MicMixerStatus::Waiting | MicMixerStatus::Active | MicMixerStatus::NotWorking => {
                if status == MicMixerStatus::NotWorking {
                    self.not_working_ui(ui);
                }
                ui.horizontal(|ui| {
                    let message = match status {
                        MicMixerStatus::Active => {
                            "Apps using this mic hear the source when you're on air."
                        }
                        MicMixerStatus::NotWorking => "Apps won't hear the source yet.",
                        _ => "Waiting for an app to start using the mic.",
                    };
                    ui.label(RichText::new(message).small().color(weak));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = RichText::new("Uninstall").small().color(weak);
                        let uninstall = egui::Button::new(label).frame_when_inactive(false);
                        if ui
                            .add(uninstall)
                            .on_hover_text("Remove the mic mixer from Windows")
                            .clicked()
                        {
                            self.uninstall_mic_mixer();
                        }
                        if status != MicMixerStatus::Active {
                            let label = RichText::new("Test").small().color(weak);
                            let test = egui::Button::new(label).frame_when_inactive(false);
                            if ui
                                .add(test)
                                .on_hover_text(
                                    "Record from the mic for a moment to check the mixer runs",
                                )
                                .clicked()
                            {
                                self.start_mixer_check();
                            }
                        }
                        if status == MicMixerStatus::NotWorking {
                            let label = RichText::new("Save report").small().color(weak);
                            let report = egui::Button::new(label).frame_when_inactive(false);
                            if ui
                                .add(report)
                                .on_hover_text("Save a diagnostic report to send to the developer")
                                .clicked()
                            {
                                self.save_diagnostic_report();
                            }
                        }
                    });
                });
                if status == MicMixerStatus::NotWorking {
                    self.report_result_ui(ui);
                }
            }
        }
    }

    /// Shows the chosen source like a closed drop-down; clicking it opens
    /// [`Self::source_picker_modal`].
    fn source_picker(&mut self, ui: &mut egui::Ui) {
        let mut selected = egui::Atoms::new(self.source_label());
        if let Some(icon) = self.selected_application_icon() {
            selected.push_left(icon);
        }
        let chevron = RichText::new(icon::CHEVRON_DOWN).size(11.0);
        let button = egui::Button::new(selected)
            .right_text(chevron)
            .min_size(egui::vec2(
                ui.available_width(),
                ui.spacing().interact_size.y,
            ));
        if ui
            .add(button)
            .on_hover_text("Choose the app or device to play")
            .clicked()
        {
            self.source_search.clear();
            self.source_search_needs_focus = true;
            self.source_picker_open = true;
        }
    }

    /// Applications and whole devices in one searchable list, so choosing a source is
    /// one click, or a few keystrokes and Enter. A modal rather than a drop-down, so the
    /// list fits the window however many apps are running.
    fn source_picker_modal(&mut self, ui: &egui::Ui) {
        if !self.source_picker_open {
            return;
        }
        let dark_mode = ui.visuals().dark_mode;
        let list_height =
            (ui.max_rect().height() - SOURCE_MODAL_CHROME).max(SOURCE_LIST_MIN_HEIGHT);
        let modal = egui::Modal::new(egui::Id::unique("source-picker"))
            .frame(widgets::modal_frame(dark_mode))
            .show(ui.ctx(), |ui| {
                ui.set_width(SOURCE_MODAL_WIDTH);
                let mut close = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Choose a source").font(theme::display_font(20.0)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = widgets::quiet_icon_button(ui, icon::CLOSE)
                            .on_hover_text("Close")
                            .clicked();
                    });
                });
                ui.add_space(4.0);
                let picked = self.source_menu(ui, list_height);
                if let Some(source) = picked {
                    self.settings.source = source;
                    close = true;
                }
                close
            });
        if modal.inner || modal.should_close() {
            self.source_picker_open = false;
        }
    }

    /// The chosen app's icon for the closed picker, or nothing for a device.
    fn selected_application_icon(&self) -> Option<egui::Image<'static>> {
        let SoundSource::Application { executable } = &self.settings.source else {
            return None;
        };
        let texture = self.applications.find(executable)?.icon.as_ref()?;
        Some(egui::Image::new(texture).fit_to_exact_size(egui::Vec2::splat(APP_ICON_SIZE)))
    }

    /// The search box and the list under it, at most `list_height` tall. Returns the
    /// source clicked, or the first match when Enter is pressed in the search box.
    fn source_menu(&mut self, ui: &mut egui::Ui, list_height: f32) -> Option<SoundSource> {
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.source_search)
                .hint_text("Search apps and devices…")
                .margin(egui::vec2(10.0, 7.0))
                .desired_width(f32::INFINITY),
        );
        if self.source_search_needs_focus {
            search.request_focus();
            self.source_search_needs_focus = false;
        }
        let query = SearchQuery::new(&self.source_search);
        let choices = self.source_choices(&query);
        let enter_pressed =
            search.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if enter_pressed {
            return choices.first().map(|choice| choice.source.clone());
        }
        let list_size = egui::vec2(ui.available_width(), list_height);
        ui.allocate_ui(list_size, |ui| {
            source_list(ui, &choices, &self.settings.source)
        })
        .inner
    }

    /// Every source matching `query`: the saved app first if it isn't running, then
    /// running apps, then whole devices.
    fn source_choices(&self, query: &SearchQuery) -> Vec<SourceChoice<'_>> {
        let saved_but_not_running = match &self.settings.source {
            SoundSource::Application { executable }
                if !executable.is_empty() && self.applications.find(executable).is_none() =>
            {
                Some(SourceChoice::application_not_running(executable))
            }
            _ => None,
        };
        let running = self
            .applications
            .choices()
            .iter()
            .filter(|application| application.matches(query))
            .map(SourceChoice::application);
        let devices = self
            .endpoints
            .render
            .iter()
            .filter(|endpoint| query.matches_text(&endpoint.name))
            .map(SourceChoice::device);
        saved_but_not_running
            .filter(|choice| query.matches_text(choice.name))
            .into_iter()
            .chain(running)
            .chain(devices)
            .collect()
    }

    fn source_label(&self) -> String {
        const PLACEHOLDER: &str = "Choose an app…";
        match &self.settings.source {
            SoundSource::Application { executable } if executable.is_empty() => {
                PLACEHOLDER.to_owned()
            }
            SoundSource::Application { executable } => self
                .applications
                .find(executable)
                .map_or_else(|| executable.clone(), |choice| choice.display_name.clone()),
            SoundSource::DeviceLoopback { device_id } => {
                find_endpoint(&self.endpoints.render, device_id).map_or_else(
                    || PLACEHOLDER.to_owned(),
                    |endpoint| format!("Everything on {}", endpoint.name),
                )
            }
        }
    }

    fn microphone_picker(&mut self, ui: &mut egui::Ui) {
        let selected = self
            .settings
            .microphone_device_id
            .as_ref()
            .and_then(|id| find_endpoint(&self.endpoints.capture, id))
            .map_or_else(|| "None".to_owned(), |endpoint| endpoint.name.clone());
        // Right to left, so the picker takes whatever the mute button leaves.
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let right_to_left = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(row, right_to_left, |ui| {
            self.mute_button(ui);
            egui::ComboBox::from_id_salt("microphone")
                .selected_text(selected)
                .icon(widgets::paint_chevron)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.settings.microphone_device_id, None, "None");
                    for endpoint in &self.endpoints.capture {
                        ui.selectable_value(
                            &mut self.settings.microphone_device_id,
                            Some(endpoint.id.clone()),
                            &endpoint.name,
                        );
                    }
                });
        });
    }

    /// Mutes your own voice while the source keeps playing. Muted is tinted red so it
    /// can't be missed.
    fn mute_button(&mut self, ui: &mut egui::Ui) {
        let has_microphone = self.settings.microphone_device_id.is_some();
        let live = self.controls.is_microphone_on_air();
        let error = Palette::of(ui).error;
        let (glyph, hint) = if live {
            (icon::MICROPHONE, "Your voice is live: click to mute")
        } else {
            (icon::MICROPHONE_OFF, "Your voice is muted: click to unmute")
        };
        let mut button = egui::Button::new(RichText::new(glyph).size(15.0));
        if !live {
            button = egui::Button::new(RichText::new(glyph).size(15.0).color(error))
                .fill(error.gamma_multiply(0.15));
        }
        let side = ui.spacing().interact_size.y;
        if ui
            .add_enabled_ui(has_microphone, |ui| {
                widgets::add_square_button(ui, button, side)
            })
            .inner
            .on_hover_text(hint)
            .clicked()
        {
            self.controls.set_microphone_on_air(!live);
        }
    }

    /// Hotkeys and window options, over a dimmed window. Escape or a click outside
    /// closes it too.
    fn settings_modal(&mut self, ui: &egui::Ui) {
        if !self.settings_open {
            return;
        }
        let dark_mode = ui.visuals().dark_mode;
        let modal = egui::Modal::new(egui::Id::unique("settings"))
            .frame(widgets::modal_frame(dark_mode))
            .show(ui.ctx(), |ui| {
                ui.set_width(SETTINGS_WIDTH);
                let mut close = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").font(theme::display_font(20.0)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = widgets::quiet_icon_button(ui, icon::CLOSE)
                            .on_hover_text("Close")
                            .clicked();
                    });
                });
                ui.add_space(8.0);
                self.hotkeys_ui(ui);
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                self.window_ui(ui);
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                self.troubleshooting_ui(ui);
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= ui.button("Done").clicked();
                });
                close
            });
        if modal.inner || modal.should_close() {
            self.settings_open = false;
        }
    }

    fn hotkeys_ui(&mut self, ui: &mut egui::Ui) {
        let palette = Palette::of(ui);
        widgets::card_title(ui, "Hotkeys", |_| {});
        if self.hotkeys.is_none() {
            ui.label(RichText::new("Hotkeys are unavailable.").color(palette.error));
            return;
        }
        let mut to_apply = Vec::new();
        egui::Grid::new("hotkeys")
            .num_columns(2)
            .spacing(egui::vec2(16.0, 8.0))
            .show(ui, |ui| {
                for action in HotkeyAction::ALL {
                    ui.label(action.label());
                    let draft = self.hotkey_drafts.entry(action).or_default();
                    let field = egui::TextEdit::singleline(draft)
                        .hint_text("None")
                        .margin(egui::vec2(8.0, 6.0));
                    let field_size = [HOTKEY_FIELD_WIDTH, ui.spacing().interact_size.y];
                    if ui.add_sized(field_size, field).lost_focus() {
                        to_apply.push((action, draft.clone()));
                    }
                    ui.end_row();
                    if let Some(error) = self.hotkey_errors.get(&action) {
                        ui.label("");
                        ui.label(RichText::new(error).color(palette.error).small());
                        ui.end_row();
                    }
                }
            });
        for (action, binding) in to_apply {
            self.apply_hotkey(action, &binding);
        }
        ui.label(
            RichText::new("Type a combo like Ctrl+Shift+F9. Works in the background.")
                .small()
                .color(palette.weak_text),
        );
    }

    fn troubleshooting_ui(&mut self, ui: &mut egui::Ui) {
        let palette = Palette::of(ui);
        widgets::card_title(ui, "Troubleshooting", |_| {});
        if ui
            .button("Save diagnostic report")
            .on_hover_text("Saves a text file; nothing is sent anywhere")
            .clicked()
        {
            self.save_diagnostic_report();
        }
        ui.label(
            RichText::new(
                "If apps don't hear SoundMixir, send this file to whoever helps you. It lists \
                 your audio devices, the mic mixer's setup and recent logs.",
            )
            .small()
            .color(palette.weak_text),
        );
        self.report_result_ui(ui);
    }

    fn window_ui(&mut self, ui: &mut egui::Ui) {
        let palette = Palette::of(ui);
        widgets::card_title(ui, "Window", |_| {});
        if self.tray.is_none() {
            ui.label(RichText::new("The tray icon is unavailable.").color(palette.error));
            return;
        }
        ui.checkbox(
            &mut self.settings.hide_to_tray,
            "Hide to the tray when minimized or closed",
        );
        ui.label(
            RichText::new("Click the tray icon to bring the window back; quit from its menu.")
                .small()
                .color(palette.weak_text),
        );
    }
}

fn hide_window(context: &egui::Context) {
    context.send_viewport_cmd(egui::ViewportCommand::Visible(false));
}

fn show_window(context: &egui::Context) {
    context.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    context.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    context.send_viewport_cmd(egui::ViewportCommand::Focus);
}

impl From<ThemeChoice> for egui::ThemePreference {
    fn from(choice: ThemeChoice) -> Self {
        match choice {
            ThemeChoice::System => Self::System,
            ThemeChoice::Light => Self::Light,
            ThemeChoice::Dark => Self::Dark,
        }
    }
}

fn find_endpoint<'a>(endpoints: &'a [AudioEndpoint], id: &str) -> Option<&'a AudioEndpoint> {
    endpoints.iter().find(|endpoint| endpoint.id == id)
}

/// One row of the source menu.
struct SourceChoice<'a> {
    source: SoundSource,
    name: &'a str,
    /// Shown dimmed on the right, e.g. the file name beside a friendly name, so two
    /// apps with similar names can be told apart.
    detail: Option<&'a str>,
    icon: Option<&'a egui::TextureHandle>,
}

impl<'a> SourceChoice<'a> {
    fn application(application: &'a ApplicationChoice) -> Self {
        Self {
            source: SoundSource::Application {
                executable: application.executable.clone(),
            },
            name: &application.display_name,
            detail: application
                .has_friendly_name()
                .then_some(application.executable.as_str()),
            icon: application.icon.as_ref(),
        }
    }

    fn application_not_running(executable: &'a str) -> Self {
        Self {
            source: SoundSource::Application {
                executable: executable.to_owned(),
            },
            name: executable,
            detail: Some("not running"),
            icon: None,
        }
    }

    fn device(endpoint: &'a AudioEndpoint) -> Self {
        Self {
            source: SoundSource::DeviceLoopback {
                device_id: endpoint.id.clone(),
            },
            name: &endpoint.name,
            detail: None,
            icon: None,
        }
    }

    fn is_device(&self) -> bool {
        matches!(self.source, SoundSource::DeviceLoopback { .. })
    }
}

/// Shows `choices` under their section headings and returns the one clicked, if any.
fn source_list(
    ui: &mut egui::Ui,
    choices: &[SourceChoice<'_>],
    current: &SoundSource,
) -> Option<SoundSource> {
    let (devices, applications): (Vec<&SourceChoice<'_>>, Vec<&SourceChoice<'_>>) =
        choices.iter().partition(|choice| choice.is_device());
    // A fixed height, so the dialog doesn't jump about as the search narrows the list.
    egui::ScrollArea::vertical()
        .max_height(ui.available_height())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if choices.is_empty() {
                ui.label(RichText::new("Nothing matches").weak());
            }
            let mut picked = None;
            if !applications.is_empty() {
                ui.label(RichText::new("Applications").small().weak());
                picked = source_rows(ui, &applications, current);
            }
            if !devices.is_empty() {
                ui.separator();
                ui.label(RichText::new("Everything playing on").small().weak());
                picked = picked.or(source_rows(ui, &devices, current));
            }
            picked
        })
        .inner
}

fn source_rows(
    ui: &mut egui::Ui,
    choices: &[&SourceChoice<'_>],
    current: &SoundSource,
) -> Option<SoundSource> {
    let mut picked = None;
    for choice in choices {
        if source_row(ui, choice, choice.source == *current).clicked() {
            picked = Some(choice.source.clone());
        }
    }
    picked
}

/// A full-width row: the app's icon, its name, and its detail on the right. Devices
/// have no icon, so their rows leave out the icon slot.
fn source_row(ui: &mut egui::Ui, choice: &SourceChoice<'_>, selected: bool) -> egui::Response {
    let mut row = if choice.is_device() {
        egui::Button::selectable(selected, choice.name)
    } else {
        egui::Button::selectable(selected, (application_icon(choice), choice.name))
    };
    row = row.min_size(egui::vec2(ui.available_width(), 0.0));
    if let Some(detail) = choice.detail {
        row = row.shortcut_text(RichText::new(detail).small());
    }
    ui.add(row)
}

/// The app's icon, or a blank of the same size so names stay aligned.
fn application_icon<'a>(choice: &SourceChoice<'a>) -> egui::Atom<'a> {
    let size = egui::Vec2::splat(APP_ICON_SIZE);
    match choice.icon {
        Some(texture) => egui::Image::new(texture).fit_to_exact_size(size).into(),
        None => egui::Atom::custom(egui::IdSalt::new(choice.name), size),
    }
}

/// The brand mark as a texture for the header.
fn load_mark(context: &egui::Context) -> Option<egui::TextureHandle> {
    let icon = eframe::icon_data::from_png_bytes(theme::MARK_PNG)
        .map_err(|error| log::warn!("could not decode the mark: {error}"))
        .ok()?;
    let size = [icon.width as usize, icon.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
    Some(context.load_texture("soundmixir-mark", image, egui::TextureOptions::LINEAR))
}
