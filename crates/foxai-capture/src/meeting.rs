//! Meeting detection (macOS).
//!
//! The app only *offers* to start a meeting when the microphone is already in
//! use by another process **and** a known meeting app or browser tab is on
//! screen. It never starts recording on its own. The decision is a pure
//! function ([`detected`]) so the rules are unit tested without CoreAudio or a
//! window server; [`probe`] gathers the two inputs on macOS.
//!
//! Reading CoreAudio's "is running somewhere" flag needs no permission. Window
//! owner names are always readable; window titles need Screen Recording, which
//! the app already asks for.

/// One on-screen window, reduced to the two fields the detector needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// Application (owner) name, for example `zoom.us` or `Safari`.
    pub app: String,
    /// Window title.
    pub title: String,
}

/// Browser owner names whose window titles can name a Google Meet call.
const BROWSERS: &[&str] = &[
    "safari",
    "google chrome",
    "chrome",
    "firefox",
    "microsoft edge",
    "edge",
    "arc",
    "brave browser",
    "brave",
    "opera",
    "vivaldi",
];

/// True when `haystack` contains `word` as a whole word (split on anything that
/// is not alphanumeric).
fn has_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|token| token == word)
}

/// A browser title that names a Microsoft Teams meeting or call.
///
/// Teams web titles look like `Meeting | Microsoft Teams`, `Call | Microsoft
/// Teams` or a `teams.microsoft.com/...`/`teams.live.com/...` tab. The name or
/// host alone is not enough: a `Chat | Microsoft Teams` tab that is merely open
/// must not count, so a meeting/call hint is required as well.
fn teams_web_title(title: &str) -> bool {
    let named = title.contains("microsoft teams")
        || title.contains("teams.microsoft.com")
        || title.contains("teams.live.com");
    let meeting_hint = title.contains("meeting") || has_word(title, "call");
    named && meeting_hint
}

/// A Discord window title that suggests an active voice or video call.
///
/// Discord desktop window titles look like `Discord`, `#voice-general | Discord`
/// or `general | Discord`. A plain `Discord` window (the app simply being open)
/// must not count, so the title needs `voice connected`, the word `call`, or a
/// `#`/`@` channel whose name contains `voice`. This still runs behind the
/// mic-in-use signal that [`detected`] requires.
fn discord_call_title(title: &str) -> bool {
    title.contains("voice connected")
        || has_word(title, "call")
        || ((title.contains('#') || title.contains('@')) && title.contains("voice"))
}

/// Human name of the meeting app a window belongs to, if any.
///
/// The matching is deliberately conservative: Slack only counts while a huddle
/// window is present, and Google Meet, Zoom, Teams, Webex, Whereby and Jitsi are
/// only recognised inside a browser title (the native apps are matched by their
/// owner name). Discord only counts while its title suggests a call.
pub fn match_window(app: &str, title: &str) -> Option<&'static str> {
    let app = app.trim().to_ascii_lowercase();
    let title = title.trim().to_ascii_lowercase();
    let is_browser = BROWSERS
        .iter()
        .any(|browser| app == *browser || app.contains(*browser));

    if is_browser {
        if title.contains("google meet") || title.contains("meet.google") {
            return Some("Google Meet");
        }
        // Zoom's web client: `/wc/` join links and the app.zoom.us host.
        if title.contains("zoom meeting")
            || title.contains("zoom webinar")
            || title.contains("app.zoom.us")
            || title.contains("zoom.us/wc")
        {
            return Some("Zoom");
        }
        if teams_web_title(&title) {
            return Some("Microsoft Teams");
        }
        if title.contains("webex") {
            return Some("Webex");
        }
        if title.contains("whereby") {
            return Some("Whereby");
        }
        if title.contains("jitsi") {
            return Some("Jitsi Meet");
        }
    }

    if app.contains("zoom") {
        return Some("Zoom");
    }
    if app.contains("teams") {
        return Some("Microsoft Teams");
    }
    if app.contains("webex") {
        return Some("Webex");
    }
    if app.contains("discord") && discord_call_title(&title) {
        return Some("Discord");
    }
    if app.contains("facetime") {
        return Some("FaceTime");
    }
    if app.contains("slack") && title.contains("huddle") {
        return Some("Slack huddle");
    }
    if app == "google meet" || app == "meet" {
        return Some("Google Meet");
    }
    None
}

/// The first known meeting app among `windows`, in window order.
pub fn meeting_app(windows: &[WindowInfo]) -> Option<&'static str> {
    windows
        .iter()
        .find_map(|window| match_window(&window.app, &window.title))
}

/// A detected call: the meeting app and the window title that matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCall {
    /// Human name of the meeting app, for example `Zoom`.
    pub app: &'static str,
    /// The matching window title, used only to learn a title keyword.
    pub title: String,
}

/// The first known meeting-call window among `windows`, with its title.
pub fn detected_call_window(windows: &[WindowInfo]) -> Option<DetectedCall> {
    windows.iter().find_map(|window| {
        match_window(&window.app, &window.title).map(|app| DetectedCall {
            app,
            title: window.title.clone(),
        })
    })
}

/// Decide whether a call is likely in progress.
///
/// `our_capture` suppresses the microphone signal while the app's own audio
/// helper is running, so FinalClues never detects itself. `mic_in_use` is
/// another process using a microphone, and `windows` is the current window
/// list.
pub fn detected(
    mic_in_use: bool,
    windows: &[WindowInfo],
    our_capture: bool,
) -> Option<&'static str> {
    detected_call(mic_in_use, windows, our_capture).map(|call| call.app)
}

/// Like [`detected`], but keeps the matching window title so the app can learn
/// a per-call folder suggestion.
pub fn detected_call(
    mic_in_use: bool,
    windows: &[WindowInfo],
    our_capture: bool,
) -> Option<DetectedCall> {
    if our_capture || !mic_in_use {
        return None;
    }
    detected_call_window(windows)
}

/// The current inputs for [`detected`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Probe {
    /// Another process is using a microphone.
    pub mic_in_use: bool,
    /// On-screen windows.
    pub windows: Vec<WindowInfo>,
}

/// Read the microphone flag and the window list (empty off macOS).
pub fn probe() -> Probe {
    #[cfg(target_os = "macos")]
    {
        Probe {
            mic_in_use: microphone_in_use(),
            windows: open_windows(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Probe::default()
    }
}

/// True when any input-capable audio device is running for some process.
#[cfg(target_os = "macos")]
pub fn microphone_in_use() -> bool {
    core_audio::input_device_running()
}

/// True when any input-capable audio device is running for some process.
#[cfg(not(target_os = "macos"))]
pub fn microphone_in_use() -> bool {
    false
}

/// The on-screen window list (owner name and title).
#[cfg(target_os = "macos")]
pub fn open_windows() -> Vec<WindowInfo> {
    xcap::Window::all()
        .map(|windows| {
            windows
                .into_iter()
                .filter_map(|window| {
                    let app = window.app_name().ok()?;
                    let title = window.title().unwrap_or_default();
                    Some(WindowInfo { app, title })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The on-screen window list (empty off macOS).
#[cfg(not(target_os = "macos"))]
pub fn open_windows() -> Vec<WindowInfo> {
    Vec::new()
}

/// Minimal CoreAudio bindings: list devices, keep the ones with input streams,
/// and ask whether such a device is running somewhere.
#[cfg(target_os = "macos")]
mod core_audio {
    use std::ffi::c_void;

    #[repr(C)]
    struct PropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    const SYSTEM_OBJECT: u32 = 1;
    /// `kAudioObjectPropertyScopeGlobal` (`'glob'`).
    const SCOPE_GLOBAL: u32 = 0x676c_6f62;
    /// `kAudioDevicePropertyScopeInput` (`'inpt'`).
    const SCOPE_INPUT: u32 = 0x696e_7074;
    const ELEMENT_MAIN: u32 = 0;
    /// `kAudioHardwarePropertyDevices` (`'dev#'`).
    const PROPERTY_DEVICES: u32 = 0x6465_7623;
    /// `kAudioDevicePropertyStreams` (`'stm#'`).
    const PROPERTY_STREAMS: u32 = 0x7374_6d23;
    /// `kAudioDevicePropertyDeviceIsRunningSomewhere` (`'gone'`).
    const PROPERTY_RUNNING_SOMEWHERE: u32 = 0x676f_6e65;

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object_id: u32,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            data_size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    fn address(selector: u32, scope: u32) -> PropertyAddress {
        PropertyAddress {
            selector,
            scope,
            element: ELEMENT_MAIN,
        }
    }

    fn read_devices() -> Vec<u32> {
        let mut size = 0u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                SYSTEM_OBJECT,
                &address(PROPERTY_DEVICES, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                std::ptr::null_mut(),
            )
        };
        if status != 0 || size == 0 {
            return Vec::new();
        }
        let count = size as usize / std::mem::size_of::<u32>();
        let mut devices = vec![0u32; count];
        let status = unsafe {
            AudioObjectGetPropertyData(
                SYSTEM_OBJECT,
                &address(PROPERTY_DEVICES, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                devices.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return Vec::new();
        }
        devices.truncate(size as usize / std::mem::size_of::<u32>());
        devices
    }

    /// True when the device has at least one input stream.
    fn has_input(device: u32) -> bool {
        let mut size = 0u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                device,
                &address(PROPERTY_STREAMS, SCOPE_INPUT),
                0,
                std::ptr::null(),
                &mut size,
                std::ptr::null_mut(),
            )
        };
        status == 0 && size > 0
    }

    fn is_running(device: u32) -> bool {
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut running = 0u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                device,
                &address(PROPERTY_RUNNING_SOMEWHERE, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                (&mut running as *mut u32).cast::<c_void>(),
            )
        };
        status == 0 && running != 0
    }

    pub fn input_device_running() -> bool {
        read_devices()
            .into_iter()
            .any(|device| has_input(device) && is_running(device))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(app: &str, title: &str) -> WindowInfo {
        WindowInfo {
            app: app.to_owned(),
            title: title.to_owned(),
        }
    }

    #[test]
    fn known_apps_are_recognised() {
        assert_eq!(match_window("zoom.us", ""), Some("Zoom"));
        assert_eq!(
            match_window("Microsoft Teams", "Weekly sync"),
            Some("Microsoft Teams")
        );
        assert_eq!(match_window("Webex", ""), Some("Webex"));
        assert_eq!(match_window("FaceTime", ""), Some("FaceTime"));
        assert_eq!(
            match_window("Slack", "Huddle with Sam"),
            Some("Slack huddle")
        );
        assert_eq!(match_window("Slack", "general — Acme"), None);
        assert_eq!(match_window("Notes", "Zoom notes"), None);
    }

    #[test]
    fn google_meet_needs_a_browser_title() {
        assert_eq!(
            match_window("Safari", "Google Meet – Standup"),
            Some("Google Meet")
        );
        assert_eq!(
            match_window("Google Chrome", "meet.google.com/abc-defg-hij"),
            Some("Google Meet")
        );
        assert_eq!(match_window("Arc", "Inbox"), None);
        assert_eq!(match_window("Finder", "meet.google.com"), None);
    }

    #[test]
    fn zoom_web_client_needs_a_meeting_title() {
        assert_eq!(
            match_window("Google Chrome", "Zoom Meeting - Weekly sync"),
            Some("Zoom")
        );
        assert_eq!(match_window("Safari", "Zoom Webinar - Acme"), Some("Zoom"));
        assert_eq!(
            match_window("Firefox", "app.zoom.us/wc/12345/join"),
            Some("Zoom")
        );
        assert_eq!(
            match_window("Microsoft Edge", "https://us02web.zoom.us/wc/join/123"),
            Some("Zoom")
        );
        // A Zoom marketing page is not a call.
        assert_eq!(match_window("Google Chrome", "Zoom pricing - Google"), None);
        assert_eq!(match_window("Safari", "Zoom - Wikipedia"), None);
    }

    #[test]
    fn teams_web_needs_a_meeting_hint() {
        assert_eq!(
            match_window("Google Chrome", "Chat | Microsoft Teams"),
            None
        );
        assert_eq!(match_window("Safari", "Activity | Microsoft Teams"), None);
        assert_eq!(
            match_window("Google Chrome", "Meeting | Microsoft Teams"),
            Some("Microsoft Teams")
        );
        assert_eq!(
            match_window("Safari", "Call | Microsoft Teams"),
            Some("Microsoft Teams")
        );
        assert_eq!(
            match_window("Arc", "teams.microsoft.com/l/meetup-join/19:meeting"),
            Some("Microsoft Teams")
        );
        assert_eq!(
            match_window("Firefox", "teams.live.com/meet/123 - Call"),
            Some("Microsoft Teams")
        );
        // A Teams marketing page or another "Teams" product is not a call.
        assert_eq!(match_window("Google Chrome", "Teams – Notion"), None);
        assert_eq!(
            match_window("Safari", "Microsoft Teams – Pricing and Plans"),
            None
        );
        assert_eq!(
            match_window("Google Chrome", "Microsoft Teams download"),
            None
        );
    }

    #[test]
    fn webex_whereby_and_jitsi_match_only_in_browsers() {
        assert_eq!(
            match_window("Google Chrome", "Webex Meeting - Acme"),
            Some("Webex")
        );
        assert_eq!(
            match_window("Safari", "Whereby - Standup room"),
            Some("Whereby")
        );
        assert_eq!(
            match_window("Firefox", "Jitsi Meet - Daily"),
            Some("Jitsi Meet")
        );
        // Desktop apps for these are not matched by title alone.
        assert_eq!(match_window("Notes", "Whereby room"), None);
        assert_eq!(match_window("Notes", "Jitsi Meet"), None);
    }

    #[test]
    fn discord_needs_a_call_hint_in_the_title() {
        assert_eq!(
            match_window("Discord", "Discord | voice connected"),
            Some("Discord")
        );
        assert_eq!(
            match_window("Discord", "#voice-general | Discord"),
            Some("Discord")
        );
        assert_eq!(
            match_window("Discord", "Discord | Call with Sam"),
            Some("Discord")
        );
        assert_eq!(
            match_window("Discord", "Discord | @voice-lounge"),
            Some("Discord")
        );
        // A plain Discord window (or a text channel) is not a call.
        assert_eq!(match_window("Discord", "Discord"), None);
        assert_eq!(match_window("Discord", "#general | Discord"), None);
    }

    #[test]
    fn detection_needs_both_signals_and_ignores_ourselves() {
        let zoom = [window("zoom.us", "Zoom Meeting")];
        assert_eq!(detected(true, &zoom, false), Some("Zoom"));
        // No microphone use: not a call.
        assert_eq!(detected(false, &zoom, false), None);
        // The app's own helper is using the mic.
        assert_eq!(detected(true, &zoom, true), None);
        // Microphone use but no known app.
        assert_eq!(detected(true, &[window("Notes", "todo")], false), None);
        assert_eq!(meeting_app(&[]), None);
    }

    #[test]
    fn detected_call_keeps_the_matching_window_title() {
        let windows = [window("Zoom", "Weekly sync - Zoom Meeting")];
        let call = detected_call(true, &windows, false).expect("a call");
        assert_eq!(call.app, "Zoom");
        assert_eq!(call.title, "Weekly sync - Zoom Meeting");
        assert_eq!(detected_call(false, &windows, false), None);
        assert_eq!(detected_call(true, &windows, true), None);
    }

    #[test]
    fn probe_matching_is_order_independent_for_the_first_known_app() {
        let windows = [
            window("Finder", "Desktop"),
            window("Safari", "Google Meet – Standup"),
            window("zoom.us", "Zoom Meeting"),
        ];
        assert_eq!(meeting_app(&windows), Some("Google Meet"));
    }
}
