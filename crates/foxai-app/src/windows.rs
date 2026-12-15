//! The single Tauri window (`overlay`), its stealth flags, and the production
//! [`WindowEmitter`] that delivers router events to it.
//!
//! There is ONE overlay window with three routes: the home start card, the live
//! meeting overlay and settings. Settings used to be a second window; it is a
//! view now, and the window becomes focusable only while it is open. Placement
//! and sizing come from [`crate::layout`]: horizontally centred, near the top of
//! the monitor under the cursor.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use foxai_core::config::Config;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{
    AppHandle, Emitter as _, LogicalPosition, LogicalSize, Manager as _, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::layout;
use crate::overlay::{OverlayStore, Route, publish};
use crate::router::{WindowEmitter, WindowTarget};

/// Label of the overlay window (from `overlay.html`). It is the only window.
pub const OVERLAY: &str = "overlay";

/// Height the page last asked for; `0` until it has measured itself.
static CONTENT_HEIGHT: AtomicU32 = AtomicU32::new(0);

/// The overlay is only as tall as its content, because the native glass fills
/// the whole window.
fn fitted_height(max: f64) -> f64 {
    match CONTENT_HEIGHT.load(Ordering::Relaxed) {
        0 => max.min(160.0),
        height => f64::from(height).min(max),
    }
}

/// The panel sizes the page animates between, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayGeometry {
    /// Width of the home start card: one column of buttons and rows.
    pub compact: f64,
    /// Reading width for the live meeting (`layout::OVERLAY_WIDTH_RATIO`).
    pub wide: f64,
    /// The tallest the overlay window may get on this display.
    pub max_height: f64,
}

/// The panel sizes for the display under the cursor.
///
/// The page owns the size animation: it needs both widths up front so it can
/// grow the transparent window to the new one before the panel animates, and
/// shrink the window only afterwards.
pub fn overlay_geometry(app: &AppHandle) -> OverlayGeometry {
    let area = active_work_area(app);
    let wide = layout::round_bounds(layout::overlay_bounds(area, false));
    let compact = layout::round_bounds(layout::overlay_bounds(area, true));
    OverlayGeometry {
        compact: compact.width,
        wide: wide.width,
        max_height: wide.height,
    }
}

/// Resize the overlay window to an explicit logical size.
///
/// This is the page's grow-first / shrink-after step: the window is never
/// allowed to be smaller than the panel while it animates, and both axes are
/// clamped to the layout so a stale page value can never push the window
/// outside the display. The height is remembered for the next show.
pub fn set_overlay_size(app: &AppHandle, width: f64, height: f64) {
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return;
    }
    CONTENT_HEIGHT.store(height.ceil() as u32, Ordering::Relaxed);
    // Clamp to the widest layout (not the current route's), so growing from the
    // compact home to the meeting width is never capped mid-transition.
    let bounds = layout::round_bounds(layout::overlay_bounds(active_work_area(app), false));
    if bounds.width < 1.0 || bounds.height < 1.0 {
        return;
    }
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let w = width.ceil().min(bounds.width);
        let h = height.ceil().min(bounds.height);
        // Keep the window's own centre (it may have been dragged), so the panel
        // grows and shrinks around its middle instead of from the left edge.
        let scale = window.scale_factor().unwrap_or(1.0);
        let current = window
            .outer_position()
            .ok()
            .zip(window.outer_size().ok())
            .map(|(pos, size)| {
                let pos = pos.to_logical::<f64>(scale);
                let size = size.to_logical::<f64>(scale);
                (pos.x, pos.y, size.width)
            });
        let _ = window.set_size(LogicalSize::new(w, h));
        if let Some((x, y, old_width)) = current
            && (old_width - w).abs() >= 1.0
        {
            let x = (x + (old_width - w) / 2.0).round();
            let _ = window.set_position(LogicalPosition::new(x, y));
        }
    }
}

/// Resize the overlay to the height of the page content.
pub fn fit_overlay(app: &AppHandle, height: f64) {
    if !height.is_finite() || height < 1.0 {
        return;
    }
    CONTENT_HEIGHT.store(height.ceil() as u32, Ordering::Relaxed);
    let bounds = overlay_bounds(app);
    if bounds.width > 0.0
        && let Some(window) = app.get_webview_window(OVERLAY)
    {
        let _ = window.set_size(LogicalSize::new(bounds.width, fitted_height(bounds.height)));
    }
}

fn webview_url(path: &str) -> WebviewUrl {
    WebviewUrl::App(path.into())
}

fn store(app: &AppHandle) -> Option<Arc<OverlayStore>> {
    app.try_state::<Arc<OverlayStore>>()
        .map(|state| Arc::clone(state.inner()))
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

/// The overlay bounds: centred near the top of the display under the cursor.
///
/// The home start card is a single column, so it gets the compact width; the
/// meeting and settings routes keep the wide reading width.
pub fn overlay_bounds(app: &AppHandle) -> layout::Rect {
    let compact = store(app).is_some_and(|store| store.is_compact());
    layout::round_bounds(layout::overlay_bounds(active_work_area(app), compact))
}

/// Recompute the overlay bounds from the monitor under the cursor.
///
/// Legacy `showOnCurrentDesktop` re-applied the fixed panel layout on every
/// show, so the overlay follows the active display and recovers if its
/// previous monitor was disconnected. Called from every show path.
///
/// While the overlay is already up the page owns its size: it grows the window
/// before animating the panel and shrinks it once the animation ends, so a
/// resize here would either clip the panel or cut the animation short. Only the
/// position is re-applied then; showing it (hidden → visible) still applies the
/// layout size.
pub fn reposition_overlay(app: &AppHandle) {
    let area = active_work_area(app);
    if area.width <= 0.0 || area.height <= 0.0 {
        // No monitor could be resolved: leave the window where it is instead
        // of moving it to a meaningless position.
        return;
    }
    let bounds = overlay_bounds(app);
    if let Some(window) = app.get_webview_window(OVERLAY) {
        if !window.is_visible().unwrap_or(false) {
            let _ = window.set_size(LogicalSize::new(bounds.width, fitted_height(bounds.height)));
        }
        if !crate::pointer::was_dragged() {
            let _ = window.set_position(LogicalPosition::new(bounds.x, bounds.y));
        }
    }
}

/// Create the single overlay window. `settings_only` (from `--settings`) only
/// changes the initial route: the same window shows the settings view.
pub fn create_all(app: &AppHandle, config: &Config, settings_only: bool) -> tauri::Result<()> {
    create_overlay(app, config)?;
    if settings_only {
        navigate(app, Route::Settings, None);
    }
    Ok(())
}

/// Create the overlay window.
pub fn create_overlay(app: &AppHandle, config: &Config) -> tauri::Result<WebviewWindow> {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        return Ok(window);
    }
    let bounds = overlay_bounds(app);
    let opacity = config.ui.opacity.clamp(0.1, 1.0);
    let mut builder = WebviewWindowBuilder::new(app, OVERLAY, webview_url("overlay.html"))
        .title("FinalClues")
        .inner_size(bounds.width, bounds.height)
        .position(bounds.x, bounds.y)
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .content_protected(true)
        // No native blur material: it reads as a solid slab. The page paints a
        // light tint, so what is behind the window stays visible.
        .theme(Some(tauri::Theme::Dark))
        // The start card and settings take the keyboard; the live meeting
        // view is non-focusable so shortcuts keep driving it.
        .focusable(true)
        .resizable(false)
        .shadow(false)
        .visible(false)
        // The page applies the configured alpha and asks for the current
        // state once it loads; this only covers a reload that misses it.
        .on_page_load(move |window, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                let _ = window.emit("panel-opacity", json!({ "alpha": opacity }));
            }
        });
    // C15 §4: the overlay is non-activating (no click takes focus away from the
    // call app), so on macOS the first click must also reach the webview; macOS
    // otherwise swallows it to activate the window. Windows has no equivalent
    // and the wry API is macOS-only in effect, so it is gated here.
    #[cfg(target_os = "macos")]
    {
        builder = builder.accept_first_mouse(true);
    }
    let window = builder.build()?;
    // The pointer loop takes the mouse back over the controls.
    window.set_ignore_cursor_events(true)?;
    Ok(window)
}

/// True while the overlay window is visible.
pub fn is_overlay_visible(app: &AppHandle) -> bool {
    app.get_webview_window(OVERLAY)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false)
}

/// Show the overlay without stealing focus, recomputing its bounds first.
///
/// The overlay-scoped global shortcuts are registered here: they only need to
/// exist while the overlay is visible.
pub fn show_overlay(app: &AppHandle) {
    reposition_overlay(app);
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.show();
    }
    crate::shortcuts::sync_overlay(app, true);
}

/// Hide the overlay and release its overlay-scoped global shortcuts.
pub fn hide_overlay(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.hide();
    }
    crate::shortcuts::sync_overlay(app, false);
}

/// How long an accelerator chord is ignored after it ran.
///
/// A tray item's accelerator and the matching global shortcut share a chord.
/// While a tray menu is open macOS puts the thread in tracking mode, so it
/// buffers the global shortcut and delivers it when the menu closes — the
/// action would run twice (once for the menu item, once for the buffered
/// shortcut). The gap is a few tens of milliseconds, so a short window swallows
/// the second activation without affecting normal, deliberate repeats.
const TOGGLE_GUARD: Duration = Duration::from_millis(250);

/// The instant each accelerator chord last ran, keyed by the chord itself.
static LAST_CHORD: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

/// True when `chord` ran within [`TOGGLE_GUARD`], so this activation is the
/// duplicate half of a tray-menu/global-shortcut collision. The first
/// activation records the instant; a blank chord is never a collision.
pub(crate) fn should_skip_chord(chord: &str) -> bool {
    if chord.is_empty() {
        return false;
    }
    let now = Instant::now();
    let mut last = LAST_CHORD
        .lock()
        .expect("chord guard mutex is not poisoned");
    if last
        .get(chord)
        .is_some_and(|at| now.duration_since(*at) < TOGGLE_GUARD)
    {
        return true;
    }
    last.insert(chord.to_owned(), now);
    false
}

/// Run a tray item's action unless its accelerator chord just ran (the buffered
/// global-shortcut half of the pair). An item with no accelerator has no key
/// equivalent, so there is nothing to collide with.
fn run_tray_action(app: &AppHandle, shortcut_action: &str, run: impl FnOnce()) {
    if let Some(chord) = tray_accelerator(&tray_config(app), shortcut_action)
        && should_skip_chord(&chord)
    {
        return;
    }
    run();
}

/// Show/hide the overlay (the `toggle_overlay` / `toggle_visibility` shortcuts
/// and the tray's Show/Hide item).
pub fn toggle_overlay(app: &AppHandle) {
    let visible = app
        .get_webview_window(OVERLAY)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);
    if visible {
        hide_overlay(app);
    } else {
        show_overlay(app);
    }
}

/// Switch the overlay to `route` and show it.
///
/// Settings, Home (the start card) and a saved (read-only) meeting become
/// focusable so their fields and rows take the keyboard; they do not steal
/// focus merely by being shown. The live meeting is non-focusable so shortcuts
/// keep driving it (the page asks for focus while naming a folder). Every
/// route is still one window; the page hides the routes that are not active,
/// so panels never stack.
pub fn navigate(app: &AppHandle, route: Route, section: Option<&str>) {
    let live = if let Some(store) = store(app) {
        store.set_route(route);
        store.is_live_meeting()
    } else {
        false
    };
    // Publish the state (which carries the meeting header, including whether it
    // is the live or a saved meeting) before the route event, so the page never
    // paints a saved meeting as the live glass route for a frame.
    emit_overlay_state(app);
    if let Some(window) = app.get_webview_window(OVERLAY) {
        if route == Route::Settings {
            let _ = window.set_focusable(true);
            let _ = window.show();
            let _ = window.set_focus();
        } else if !live {
            // The start card and a saved (read-only) meeting need the
            // keyboard (Tab between rows, naming a folder) but do not steal
            // focus when they are merely shown.
            let _ = window.set_focusable(true);
        } else {
            let _ = window.set_focusable(false);
        }
        let _ = window.emit(
            "route-changed",
            json!({ "route": route.as_str(), "section": section }),
        );
    }
    show_overlay(app);
    if let Some(section) = section
        && let Some(window) = app.get_webview_window(OVERLAY)
    {
        let _ = window.emit("reveal-section", json!({ "section": section }));
    }
}

/// Make the overlay window focusable (or not) and take focus when asked.
///
/// The live meeting is normally non-focusable so global shortcuts keep driving
/// it; the "Save as folder" name field needs the keyboard for a moment.
pub fn set_focusable(app: &AppHandle, focusable: bool) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.set_focusable(focusable);
        if focusable {
            let _ = window.set_focus();
        }
    }
}

/// Show the settings view (compatibility name used by the CLI, tray and
/// shortcuts).
pub fn show_settings(app: &AppHandle) {
    navigate(app, Route::Settings, None);
}

/// Show the settings view and scroll to a section (`account`, `notice`,
/// `permissions`, `shortcuts`).
pub fn show_settings_section(app: &AppHandle, section: &str) {
    navigate(app, Route::Settings, Some(section));
}

/// Apply the live configuration: overlay alpha, click-through, the idle hint's
/// shortcut and the global shortcuts.
pub fn apply_config(app: &AppHandle, config: &Config) {
    apply_opacity(app, config.ui.opacity);
    apply_click_through(app, config.ui.click_through);
    if let Some(store) = store(app) {
        let shortcut = config
            .shortcuts
            .get("toggle_voice")
            .map(String::as_str)
            .unwrap_or_default();
        store.set_listen_shortcut(shortcut);
        let mode_shortcut = config
            .shortcuts
            .get("toggle_mode")
            .map(String::as_str)
            .unwrap_or_default();
        store.set_mode_shortcut(mode_shortcut);
        let cycle_tabs_shortcut = config
            .shortcuts
            .get("cycle_tabs")
            .map(String::as_str)
            .unwrap_or_default();
        store.set_cycle_tabs_shortcut(cycle_tabs_shortcut);
        let screenshot_shortcut = config
            .shortcuts
            .get("screenshot")
            .map(String::as_str)
            .unwrap_or_default();
        store.set_screenshot_shortcut(screenshot_shortcut);
    }
    crate::shortcuts::register(app, config);
    // The tray menu shows each item's configured accelerator, so rebuild it on
    // every configuration reload (the watcher calls this).
    refresh_tray_menu(app);
}

/// Send the overlay background alpha to the renderer (CSS `--panel-alpha`).
pub fn apply_opacity(app: &AppHandle, opacity: f64) {
    let alpha = opacity.clamp(0.1, 1.0);
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.emit("panel-opacity", json!({ "alpha": alpha }));
    }
}

/// Apply the click-through setting to the overlay.
pub fn apply_click_through(app: &AppHandle, click_through: bool) {
    if let Some(store) = store(app) {
        store.set_click_through(click_through);
        set_tray_listening(app, store.snapshot().listening);
    }
    emit_overlay_state(app);
}

/// Push the current overlay state to the page.
pub fn emit_overlay_state(app: &AppHandle) {
    let Some(store) = store(app) else {
        return;
    };
    publish(&TauriEmitter::new(app.clone()), &store);
}

/// Scroll the overlay by `(dy, dx)` pixels (the `scroll_*` shortcuts).
pub fn scroll_overlay(app: &AppHandle, dy: f64, dx: f64) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.emit("llm-scroll", json!({ "dy": dy, "dx": dx }));
    }
}

/// Select the next tab of the overlay's detail area (`cycle_tabs`).
pub fn cycle_overlay_tab(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.emit("overlay-cycle-tab", json!({}));
    }
}

/// Ask the page to do something a button would do.
pub fn overlay_command(app: &AppHandle, name: &str) {
    if name == "help" {
        show_overlay(app);
    }
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.emit("overlay-command", json!({ "name": name }));
    }
}

/// Id of the menu-bar tray icon.
pub const TRAY_ID: &str = "finalclues-tray";
/// Id of the tray's Start/Stop listening item.
pub const TRAY_VOICE_ID: &str = "voice";

/// The accelerator to show next to a tray item for `action`.
///
/// The value comes from the loaded `[shortcuts]` map. `None` when the action
/// has no accelerator, it is blank, or it is not a valid menu accelerator: a
/// bad value must never stop the tray menu from building (Tauri would silently
/// drop it anyway, so returning `None` is honest and testable).
pub fn tray_accelerator(config: &Config, action: &str) -> Option<String> {
    let accelerator = config.shortcuts.get(action)?.trim();
    if accelerator.is_empty()
        || accelerator
            .parse::<muda::accelerator::Accelerator>()
            .is_err()
    {
        return None;
    }
    Some(accelerator.to_owned())
}

/// The configuration the tray menu reads accelerators from: the live session's
/// copy, or the defaults before the session is managed.
fn tray_config(app: &AppHandle) -> Config {
    app.try_state::<Arc<crate::session::Session>>()
        .map(|session| session.config())
        .unwrap_or_default()
}

/// Rebuild the tray menu from the current configuration and overlay state.
///
/// The accelerators come from the session's configuration, so the caller must
/// keep it current first (the config watcher does).
pub fn refresh_tray_menu(app: &AppHandle) {
    let listening = store(app).is_some_and(|store| store.snapshot().listening);
    set_tray_listening(app, listening);
}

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
    use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem};
    // Each item displays its configured global shortcut. The accelerators only
    // act while the menu is open (the global shortcuts keep doing the real
    // work); the existing `on_menu_event` handler runs the action once when the
    // item is clicked or its key is pressed in the open menu.
    let config = tray_config(app);
    let show = MenuItem::with_id(
        app,
        "show_hide",
        "Show/Hide overlay",
        true,
        tray_accelerator(&config, "toggle_overlay"),
    )?;
    let voice = MenuItem::with_id(
        app,
        TRAY_VOICE_ID,
        if listening {
            "Stop listening"
        } else {
            "Start listening"
        },
        true,
        tray_accelerator(&config, "toggle_voice"),
    )?;
    let settings = MenuItem::with_id(
        app,
        "settings",
        "Settings…",
        true,
        tray_accelerator(&config, "settings"),
    )?;
    let account = MenuItem::with_id(app, "account", "Account page", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, tray_accelerator(&config, "quit"))?;
    let stealth = CheckMenuItem::with_id(
        app,
        "stealth",
        "Stealth mode (clicks pass through)",
        true,
        store(app).is_some_and(|store| store.click_through()),
        tray_accelerator(&config, "click_through"),
    )?;
    let permissions = MenuItem::with_id(
        app,
        "permissions",
        "Permissions…",
        true,
        tray_accelerator(&config, "permissions"),
    )?;
    let help = MenuItem::with_id(
        app,
        "help",
        "Keyboard shortcuts",
        true,
        tray_accelerator(&config, "help"),
    )?;
    let items: Vec<&dyn IsMenuItem<tauri::Wry>> = vec![
        &show,
        &voice,
        &stealth,
        &help,
        &permissions,
        &settings,
        &account,
        &quit,
    ];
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
        // The items whose accelerator is also a global shortcut go through
        // `run_tray_action`, so a key pressed in the open menu runs once.
        "show_hide" => run_tray_action(app, "toggle_overlay", || toggle_overlay(app)),
        "stealth" => run_tray_action(app, "click_through", || {
            crate::shortcuts::toggle_click_through(app);
        }),
        "help" => run_tray_action(app, "help", || overlay_command(app, "help")),
        "voice" => run_tray_action(app, "toggle_voice", || {
            if let Some(session) = app.try_state::<Arc<crate::session::Session>>() {
                session.toggle_voice();
            }
        }),
        "permissions" => {
            if let Some(session) = app.try_state::<Arc<crate::session::Session>>() {
                session.show_permissions();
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
            // There is one window now: settings events are views in the same
            // overlay page.
            WindowTarget::Overlay | WindowTarget::Settings => Some(OVERLAY),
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
            WindowTarget::Overlay | WindowTarget::Settings => show_overlay(&self.app),
            WindowTarget::All => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emitter_targets_the_single_window() {
        assert_eq!(TauriEmitter::label(WindowTarget::Overlay), Some(OVERLAY));
        assert_eq!(
            TauriEmitter::label(WindowTarget::Settings),
            Some(OVERLAY),
            "settings is a view in the overlay now"
        );
        assert_eq!(TauriEmitter::label(WindowTarget::All), None);
    }

    #[test]
    fn a_duplicate_chord_within_the_guard_window_is_skipped() {
        // A unique chord so parallel tests never share this entry.
        assert!(!should_skip_chord("Test+Chord+1"));
        assert!(
            should_skip_chord("Test+Chord+1"),
            "the immediate repeat is the buffered global shortcut and is dropped"
        );
        // A blank chord never collides.
        assert!(!should_skip_chord(""));
        assert!(!should_skip_chord(""));
    }

    #[test]
    fn tray_accelerators_come_from_the_configuration() {
        let config = Config::default();
        // Every item that has a shortcut shows its configured accelerator.
        assert_eq!(
            tray_accelerator(&config, "toggle_overlay").as_deref(),
            Some("CmdOrCtrl+Shift+Space")
        );
        assert_eq!(
            tray_accelerator(&config, "toggle_voice").as_deref(),
            Some("Ctrl+Alt+R")
        );
        assert_eq!(
            tray_accelerator(&config, "click_through").as_deref(),
            Some("Ctrl+Alt+I")
        );
        assert_eq!(
            tray_accelerator(&config, "settings").as_deref(),
            Some("Ctrl+Alt+O")
        );
        assert_eq!(
            tray_accelerator(&config, "permissions").as_deref(),
            Some("Ctrl+Alt+P")
        );
        assert_eq!(
            tray_accelerator(&config, "help").as_deref(),
            Some("Ctrl+Alt+H")
        );
        assert_eq!(
            tray_accelerator(&config, "quit").as_deref(),
            Some("CmdOrCtrl+Alt+Q")
        );

        // The account item has no shortcut, and unknown actions have none.
        assert_eq!(tray_accelerator(&config, "account"), None);
        assert_eq!(tray_accelerator(&config, "not_real"), None);
    }

    #[test]
    fn tray_accelerators_drop_blank_and_unparseable_values() {
        let mut config = Config::default();
        config
            .shortcuts
            .insert("settings".to_owned(), "   ".to_owned());
        assert_eq!(
            tray_accelerator(&config, "settings"),
            None,
            "blank is unset"
        );

        config
            .shortcuts
            .insert("settings".to_owned(), "NotAModifier+Q".to_owned());
        assert_eq!(
            tray_accelerator(&config, "settings"),
            None,
            "an unparseable accelerator is dropped, not fatal"
        );
    }

    #[test]
    fn every_default_accelerator_parses_as_a_menu_accelerator() {
        for (path, accelerator, _) in foxai_core::config::SHORTCUTS {
            assert!(
                accelerator
                    .parse::<muda::accelerator::Accelerator>()
                    .is_ok(),
                "{path} has an accelerator the menu parser rejects: {accelerator}"
            );
        }
    }

    #[test]
    fn routes_have_stable_page_names() {
        assert_eq!(Route::parse("home"), Route::Home);
        assert_eq!(Route::parse("meeting"), Route::Meeting);
        assert_eq!(Route::parse("settings"), Route::Settings);
        assert_eq!(Route::parse("unknown"), Route::Home);
        assert_eq!(Route::Meeting.as_str(), "meeting");
    }
}
