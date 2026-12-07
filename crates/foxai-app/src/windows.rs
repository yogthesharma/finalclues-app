//! The Tauri windows (`overlay`, `diagram`, `settings`), their stealth flags,
//! and the production [`WindowEmitter`] that delivers router events to them.
//!
//! Placement and sizing come from [`crate::layout`], a straight port of the
//! legacy Electron panel layout.

use std::sync::Arc;

use foxai_core::config::Config;
use serde_json::{Value, json};
use tauri::{
    AppHandle, Emitter as _, LogicalPosition, LogicalSize, Manager as _, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::layout;
use crate::router::{WindowEmitter, WindowTarget};

/// Label of the answer overlay window (from `llm-response.html`).
pub const OVERLAY: &str = "overlay";
/// Label of the diagram window (from `diagram.html`).
pub const DIAGRAM: &str = "diagram";
/// Label of the settings window (from `settings.html`).
pub const SETTINGS: &str = "settings";

fn webview_url(path: &str) -> WebviewUrl {
    WebviewUrl::App(path.into())
}

/// The work area of the display under the cursor (falling back to the primary
/// display), converted to logical pixels.
pub fn active_work_area(app: &AppHandle) -> layout::Rect {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|cursor| app.monitor_from_point(cursor.x, cursor.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());

    match monitor {
        Some(monitor) => {
            let scale = monitor.scale_factor();
            let area = monitor.work_area();
            layout::Rect::new(
                area.position.x as f64 / scale,
                area.position.y as f64 / scale,
                area.size.width as f64 / scale,
                area.size.height as f64 / scale,
            )
        }
        None => layout::Rect::empty(),
    }
}

/// The context panel bounds, shared by the overlay and diagram windows.
fn context_bounds(app: &AppHandle) -> layout::Rect {
    layout::round_bounds(layout::compute_panel_layout(active_work_area(app)).context)
}

/// Whether the overlay should ignore mouse events.
///
/// Legacy `window.manager.js` created the overlay with
/// `setIgnoreMouseEvents(true)` and never toggled it, so the overlay is
/// click-through by default. `ui.click_through` is the user's override: the
/// default config reproduces the legacy behaviour, and setting it to `false`
/// makes the overlay interactive. The diagram panel never ignores mouse events
/// (legacy called `setIgnoreMouseEvents(false)` on it).
pub fn overlay_ignores_cursor_events(click_through: bool) -> bool {
    click_through
}

/// Recompute the overlay and diagram bounds from the monitor under the cursor.
///
/// Legacy `showOnCurrentDesktop` re-applied the fixed panel layout on every
/// show, so the panels follow the active display and recover if their previous
/// monitor was disconnected. Called from every show path.
pub fn reposition_panels(app: &AppHandle) {
    let area = active_work_area(app);
    if area.width <= 0.0 || area.height <= 0.0 {
        // No monitor could be resolved: leave the windows where they are
        // instead of moving them to a meaningless position.
        return;
    }
    let bounds = layout::round_bounds(layout::compute_panel_layout(area).context);
    for label in [OVERLAY, DIAGRAM] {
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        let _ = window.set_size(LogicalSize::new(bounds.width, bounds.height));
        let _ = window.set_position(LogicalPosition::new(bounds.x, bounds.y));
    }
}

/// Create the windows. With `settings_only` (from `--settings`) only the
/// settings window is created, and it is shown immediately.
pub fn create_all(app: &AppHandle, config: &Config, settings_only: bool) -> tauri::Result<()> {
    if settings_only {
        create_settings(app, true)?;
        return Ok(());
    }
    create_overlay(app, config)?;
    create_diagram(app)?;
    create_settings(app, false)?;
    Ok(())
}

/// Create the answer overlay.
pub fn create_overlay(app: &AppHandle, config: &Config) -> tauri::Result<WebviewWindow> {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        return Ok(window);
    }
    let bounds = context_bounds(app);
    let opacity = config.ui.opacity.clamp(0.1, 1.0);
    let window = WebviewWindowBuilder::new(app, OVERLAY, webview_url("llm-response.html"))
        .title("AI Response")
        .inner_size(bounds.width, bounds.height)
        .position(bounds.x, bounds.y)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .content_protected(true)
        .focusable(false)
        .resizable(false)
        .shadow(false)
        .visible(false)
        // The renderer installs its listener after the page loads, so apply
        // the configured alpha once loading finishes.
        .on_page_load(move |window, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                let _ = window.emit("panel-opacity", json!({ "alpha": opacity }));
            }
        })
        .build()?;
    window.set_ignore_cursor_events(overlay_ignores_cursor_events(config.ui.click_through))?;
    Ok(window)
}

/// Create the diagram overlay.
pub fn create_diagram(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(window) = app.get_webview_window(DIAGRAM) {
        return Ok(window);
    }
    let bounds = context_bounds(app);
    let window = WebviewWindowBuilder::new(app, DIAGRAM, webview_url("diagram.html"))
        .title("Diagram")
        .inner_size(bounds.width, bounds.height)
        .position(bounds.x, bounds.y)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .content_protected(true)
        .focusable(false)
        .resizable(false)
        .shadow(false)
        .visible(false)
        .build()?;
    // The diagram panel takes the mouse wheel (it is non-focusable, so
    // scrolling it never moves keyboard focus off the user's app).
    window.set_ignore_cursor_events(false)?;
    Ok(window)
}

/// Create the settings window. Settings is the only window the user types into,
/// so it stays focusable.
pub fn create_settings(app: &AppHandle, visible: bool) -> tauri::Result<WebviewWindow> {
    if let Some(window) = app.get_webview_window(SETTINGS) {
        return Ok(window);
    }
    let area = active_work_area(app);
    let (x, y) = layout::settings_position(area, 400.0);
    let window = WebviewWindowBuilder::new(app, SETTINGS, webview_url("settings.html"))
        .title("FinalClues Settings")
        .inner_size(400.0, 380.0)
        .position(x, y)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .visible(visible)
        .build()?;
    Ok(window)
}

/// Show the overlay without stealing focus, recomputing its bounds first.
pub fn show_overlay(app: &AppHandle) {
    reposition_panels(app);
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.show();
    }
}

/// Show and focus the settings window, re-centring it near the top of the
/// monitor under the cursor (legacy `showSettings` re-centred on every show).
pub fn show_settings(app: &AppHandle) {
    let Some(window) = app.get_webview_window(SETTINGS) else {
        return;
    };
    let area = active_work_area(app);
    if area.width > 0.0 {
        let (x, y) = layout::settings_position(area, 400.0);
        let _ = window.set_position(LogicalPosition::new(x, y));
    }
    let _ = window.show();
    let _ = window.set_focus();
}

/// Show the diagram overlay without stealing focus.
///
/// Asks the renderer to re-read the markdown before the window becomes
/// visible (legacy `showDiagram` sent `diagram-reload` first), and recomputes
/// the bounds so the panel follows the active display.
pub fn show_diagram(app: &AppHandle) {
    reposition_panels(app);
    if let Some(window) = app.get_webview_window(DIAGRAM) {
        let _ = window.emit("diagram-reload", json!({}));
        let _ = window.show();
    }
}

/// Hide the diagram overlay.
pub fn hide_diagram(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(DIAGRAM) {
        let _ = window.hide();
    }
}

/// Toggle the overlay and diagram together (the `toggle_overlay` shortcut).
pub fn toggle_overlay_and_diagram(app: &AppHandle) {
    let overlay_visible = app
        .get_webview_window(OVERLAY)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);
    if overlay_visible {
        if let Some(window) = app.get_webview_window(OVERLAY) {
            let _ = window.hide();
        }
        hide_diagram(app);
    } else {
        show_overlay(app);
        show_diagram(app);
    }
}

/// Apply the live configuration: overlay alpha, click-through and shortcuts.
pub fn apply_config(app: &AppHandle, config: &Config) {
    apply_opacity(app, config.ui.opacity);
    apply_click_through(app, config.ui.click_through);
    crate::shortcuts::register(app, config);
}

/// Send the overlay background alpha to the renderer (CSS `--panel-alpha`).
pub fn apply_opacity(app: &AppHandle, opacity: f64) {
    let alpha = opacity.clamp(0.1, 1.0);
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.emit("panel-opacity", json!({ "alpha": alpha }));
    }
}

/// Apply the click-through setting to the overlay (the diagram stays interactive).
pub fn apply_click_through(app: &AppHandle, click_through: bool) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.set_ignore_cursor_events(overlay_ignores_cursor_events(click_through));
    }
}

/// Scroll the answer overlay by `(dy, dx)` pixels (the `scroll_*` shortcuts).
pub fn scroll_overlay(app: &AppHandle, dy: f64, dx: f64) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.emit("llm-scroll", json!({ "dy": dy, "dx": dx }));
    }
}

/// Id of the menu-bar tray icon.
pub const TRAY_ID: &str = "finalclues-tray";
/// Id of the tray's Start/Stop listening item.
pub const TRAY_VOICE_ID: &str = "voice";

/// Create the menu-bar tray icon (the app has no Dock icon).
pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    if app.tray_by_id(TRAY_ID).is_some() {
        return Ok(());
    }
    let menu = build_tray_menu(app, false)?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))?;
    tauri::tray::TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(icon)
        .tooltip("FinalClues")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| handle_tray_menu(app, event.id.as_ref()))
        .build(app)?;
    Ok(())
}

fn build_tray_menu(
    app: &AppHandle,
    listening: bool,
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{IsMenuItem, Menu, MenuItem};
    let show = MenuItem::with_id(app, "show_hide", "Show/Hide overlay", true, None::<&str>)?;
    let voice = MenuItem::with_id(
        app,
        TRAY_VOICE_ID,
        if listening {
            "Stop listening"
        } else {
            "Start listening"
        },
        true,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let account = MenuItem::with_id(app, "account", "Account page", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let items: Vec<&dyn IsMenuItem<tauri::Wry>> = vec![&show, &voice, &settings, &account, &quit];
    Menu::with_items(app, &items)
}

/// Update the tray's listening label after a voice toggle.
pub fn set_tray_listening(app: &AppHandle, listening: bool) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    match build_tray_menu(app, listening) {
        Ok(menu) => {
            if let Err(error) = tray.set_menu(Some(menu)) {
                tracing::warn!(error = %error, "could not update the tray menu");
            }
        }
        Err(error) => tracing::warn!(error = %error, "could not rebuild the tray menu"),
    }
}

fn handle_tray_menu(app: &AppHandle, id: &str) {
    match id {
        "show_hide" => toggle_overlay_and_diagram(app),
        "voice" => {
            if let Some(session) = app.try_state::<Arc<crate::session::Session>>() {
                session.toggle_voice();
            }
        }
        "settings" => show_settings(app),
        "account" => open_account(app),
        "quit" => app.exit(0),
        _ => {}
    }
}

fn open_account(app: &AppHandle) {
    let site_url = match app.try_state::<Arc<crate::session::Session>>() {
        Some(session) => session.config().account.site_url,
        None => foxai_core::config::Config::default().account.site_url,
    };
    match crate::mapping::account_url(&site_url) {
        Some(url) => {
            if let Err(error) = open::that(&url) {
                tracing::warn!(error = %error, url, "could not open the account page");
            }
        }
        None => {
            tracing::warn!("no account.site_url is configured; cannot open the account page")
        }
    }
}

/// The production emitter: delivers router events to the Tauri windows.
pub struct TauriEmitter {
    app: AppHandle,
}

impl TauriEmitter {
    /// Wrap an app handle.
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    /// Wrap an app handle in an `Arc` for the frame sink.
    pub fn shared(app: AppHandle) -> Arc<Self> {
        Arc::new(Self::new(app))
    }

    fn label(target: WindowTarget) -> Option<&'static str> {
        match target {
            WindowTarget::Overlay => Some(OVERLAY),
            WindowTarget::Diagram => Some(DIAGRAM),
            WindowTarget::Settings => Some(SETTINGS),
            WindowTarget::All => None,
        }
    }
}

impl WindowEmitter for TauriEmitter {
    fn emit(&self, target: WindowTarget, event: &str, payload: Value) {
        match Self::label(target) {
            Some(label) => {
                let _ = self
                    .app
                    .emit_to(tauri::EventTarget::webview_window(label), event, payload);
            }
            None => {
                let _ = self.app.emit(event, payload);
            }
        }
    }

    fn reveal(&self, target: WindowTarget) {
        match target {
            WindowTarget::Overlay => show_overlay(&self.app),
            WindowTarget::Diagram => show_diagram(&self.app),
            WindowTarget::Settings => show_settings(&self.app),
            WindowTarget::All => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emitter_targets_distinct_labels() {
        assert_eq!(TauriEmitter::label(WindowTarget::Overlay), Some(OVERLAY));
        assert_eq!(TauriEmitter::label(WindowTarget::Diagram), Some(DIAGRAM));
        assert_eq!(TauriEmitter::label(WindowTarget::Settings), Some(SETTINGS));
        assert_eq!(TauriEmitter::label(WindowTarget::All), None);
    }

    #[test]
    fn overlay_click_through_matches_config() {
        // Legacy: the overlay ignored mouse events; the enabled config keeps
        // that, and disabling it makes the overlay interactive.
        assert!(overlay_ignores_cursor_events(true));
        assert!(!overlay_ignores_cursor_events(false));
    }
}
