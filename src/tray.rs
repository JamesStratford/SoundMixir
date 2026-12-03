//! The notification-area (tray) icon: the way back to the window once it is hidden, plus
//! the on-air toggles. The toggles act on [`LiveControls`] directly, like the hotkeys, so
//! they work without the window.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Context, Result};
use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::audio::controls::LiveControls;

/// The brand icon that `build.rs` embeds in the exe; winresource gives it resource id 1.
/// Loading it from the resources lets Windows pick the icon file's small, hand-tuned size.
const EXE_ICON_RESOURCE_ID: u16 = 1;

/// Something the tray asks of the window, which only the UI thread's frame can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayRequest {
    ShowWindow,
    Quit,
}

/// Keeps the tray icon alive; dropping it removes the icon.
pub struct Tray {
    _icon: TrayIcon,
    requests: Receiver<TrayRequest>,
}

struct MenuIds {
    show: MenuId,
    toggle_source: MenuId,
    toggle_microphone: MenuId,
    quit: MenuId,
}

impl Tray {
    /// Must run on the thread that runs the window's event loop, which delivers the
    /// tray's messages.
    pub fn new(controls: Arc<LiveControls>, context: egui::Context) -> Result<Self> {
        let show = MenuItem::new("Show SoundMixir", true, None);
        let toggle_source = MenuItem::new("Toggle source on air", true, None);
        let toggle_microphone = MenuItem::new("Toggle microphone", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &PredefinedMenuItem::separator(),
            &toggle_source,
            &toggle_microphone,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .context("building the tray menu")?;
        let ids = MenuIds {
            show: show.id().clone(),
            toggle_source: toggle_source.id().clone(),
            toggle_microphone: toggle_microphone.id().clone(),
            quit: quit.id().clone(),
        };

        let icon =
            Icon::from_resource(EXE_ICON_RESOURCE_ID, None).context("loading the tray icon")?;
        let tray_icon = TrayIconBuilder::new()
            .with_tooltip("SoundMixir")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .context("adding the tray icon")?;

        let (sender, requests) = channel();
        install_click_handler(sender.clone(), context.clone());
        install_menu_handler(ids, sender, controls, context);
        Ok(Self {
            _icon: tray_icon,
            requests,
        })
    }

    pub fn next_request(&self) -> Option<TrayRequest> {
        self.requests.try_recv().ok()
    }
}

fn install_click_handler(sender: Sender<TrayRequest>, context: egui::Context) {
    TrayIconEvent::set_event_handler(Some(move |event| {
        let wants_window = matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } | TrayIconEvent::DoubleClick { .. }
        );
        if wants_window {
            send_request(&sender, &context, TrayRequest::ShowWindow);
        }
    }));
}

fn install_menu_handler(
    ids: MenuIds,
    sender: Sender<TrayRequest>,
    controls: Arc<LiveControls>,
    context: egui::Context,
) {
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let id = event.id();
        if *id == ids.show {
            send_request(&sender, &context, TrayRequest::ShowWindow);
        } else if *id == ids.quit {
            send_request(&sender, &context, TrayRequest::Quit);
        } else if *id == ids.toggle_source {
            controls.toggle_source_on_air();
            context.request_repaint();
        } else if *id == ids.toggle_microphone {
            controls.toggle_microphone_on_air();
            context.request_repaint();
        }
    }));
}

/// Queues the request and wakes the UI, which handles it on its next frame. eframe runs
/// frames for a hidden window when asked to, so this works while the window is hidden.
fn send_request(sender: &Sender<TrayRequest>, context: &egui::Context, request: TrayRequest) {
    if sender.send(request).is_err() {
        log::warn!("tray request {request:?} dropped: the window has closed");
        return;
    }
    context.request_repaint();
}
