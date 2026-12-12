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

/// True when `title` is shaped like a Google Meet window title: `meet` followed
/// by optional spaces and a dash of any kind (`-`, en dash `–` U+2013, or em
/// dash `—` U+2014). Covers `Meet – abc-defg-hij` and `Meet - Weekly sync`
/// without matching `Meeting notes`, `Meetup` or `meet the team`.
fn meet_title_prefix(title: &str) -> bool {
    let Some(rest) = title.strip_prefix("meet") else {
        return false;
    };
    let rest = rest.trim_start_matches(' ');
    matches!(
        rest.chars().next(),
        Some('-') | Some('\u{2013}') | Some('\u{2014}')
    )
}

/// True when the 12 bytes are a Google Meet meeting code: three lowercase
/// letters, a dash, four lowercase letters, a dash, three lowercase letters.
fn is_meet_code(bytes: &[u8]) -> bool {
    /// `l` is a lowercase ASCII letter, `-` a hyphen.
    const SHAPE: [u8; 12] = *b"lll-llll-lll";
    bytes.iter().zip(SHAPE).all(|(byte, shape)| {
        if shape == b'l' {
            byte.is_ascii_lowercase()
        } else {
            *byte == b'-'
        }
    })
}

/// True when `title` contains a Google Meet meeting code (`abc-defg-hij`) as a
/// whole token, bounded on both sides by a non-alphanumeric character so a code
/// embedded in a longer word does not count.
fn meet_code_token(title: &str) -> bool {
    const CODE_LEN: usize = 12;
    let bytes = title.as_bytes();
    if bytes.len() < CODE_LEN {
        return false;
    }
    (0..=bytes.len() - CODE_LEN).any(|start| {
        is_meet_code(&bytes[start..start + CODE_LEN])
            && (start == 0 || !bytes[start - 1].is_ascii_alphanumeric())
            && (start + CODE_LEN == bytes.len() || !bytes[start + CODE_LEN].is_ascii_alphanumeric())
    })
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
        if title.contains("google meet")
            || title.contains("meet.google")
            || meet_title_prefix(&title)
            || meet_code_token(&title)
        {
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
            mic_in_use: other_process_using_microphone(),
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

/// True when a process other than FinalClues itself is capturing from a
/// microphone.
///
/// On macOS 14+ this uses CoreAudio's process object list, which lets the
/// detector ignore FinalClues' own audio tap by bundle id and pid. Older macOS
/// versions fall back to the device-level [`microphone_in_use`].
#[cfg(target_os = "macos")]
pub fn other_process_using_microphone() -> bool {
    core_audio::other_process_using_microphone()
}

/// True when another process is using a microphone (always false off macOS).
#[cfg(not(target_os = "macos"))]
pub fn other_process_using_microphone() -> bool {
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
/// and ask whether such a device is running somewhere. On macOS 14+ the
/// per-process "is running input" flag is used instead, so FinalClues can tell
/// its own audio tap apart from another app.
#[cfg(target_os = "macos")]
mod core_audio {
    use std::ffi::{c_char, c_void};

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
    /// `kAudioHardwarePropertyProcessObjectList` (`'prs#'`, macOS 14+).
    const PROPERTY_PROCESS_OBJECT_LIST: u32 = 0x7072_7323;
    /// `kAudioProcessPropertyIsRunningInput` (`'piri'`).
    const PROPERTY_PROCESS_IS_RUNNING_INPUT: u32 = 0x7069_7269;
    /// `kAudioProcessPropertyPID` (`'ppid'`).
    const PROPERTY_PROCESS_PID: u32 = 0x7070_6964;
    /// `kAudioProcessPropertyBundleID` (`'pbid'`).
    const PROPERTY_PROCESS_BUNDLE_ID: u32 = 0x7062_6964;
    /// `kCFStringEncodingUTF8`.
    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    /// A `CFStringRef` / `CFTypeRef`: both opaque pointers.
    type CFStringRef = *const c_void;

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
        fn AudioObjectGetPropertyDataSize(
            object_id: u32,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            data_size: *mut u32,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringGetCString(
            string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(value: CFStringRef);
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

    /// One CoreAudio process object reduced to `(pid, bundle id, running input)`.
    type ProcessInput = (i32, String, bool);

    /// True when any listed process is using a microphone and is neither
    /// FinalClues itself (by bundle id) nor this process (by pid). Pure so the
    /// exclusion rules are tested without CoreAudio.
    fn any_other_process_using_microphone(processes: &[ProcessInput]) -> bool {
        let our_pid = std::process::id() as i32;
        processes.iter().any(|(pid, bundle, running)| {
            *running && *pid != our_pid && !bundle.starts_with("com.finalclues")
        })
    }

    /// The process objects CoreAudio knows about, or `None` when the property is
    /// unavailable (macOS before 14), so the caller can fall back.
    fn process_objects() -> Option<Vec<u32>> {
        let mut size = 0u32;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                SYSTEM_OBJECT,
                &address(PROPERTY_PROCESS_OBJECT_LIST, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        let count = size as usize / std::mem::size_of::<u32>();
        let mut processes = vec![0u32; count];
        if count == 0 {
            return Some(processes);
        }
        let status = unsafe {
            AudioObjectGetPropertyData(
                SYSTEM_OBJECT,
                &address(PROPERTY_PROCESS_OBJECT_LIST, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                processes.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return None;
        }
        processes.truncate(size as usize / std::mem::size_of::<u32>());
        Some(processes)
    }

    fn process_is_running_input(process: u32) -> bool {
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut running = 0u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                process,
                &address(PROPERTY_PROCESS_IS_RUNNING_INPUT, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                (&mut running as *mut u32).cast::<c_void>(),
            )
        };
        status == 0 && running != 0
    }

    fn process_pid(process: u32) -> i32 {
        let mut size = std::mem::size_of::<i32>() as u32;
        let mut pid = 0i32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                process,
                &address(PROPERTY_PROCESS_PID, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                (&mut pid as *mut i32).cast::<c_void>(),
            )
        };
        if status == 0 { pid } else { 0 }
    }

    /// The bundle id of a process object, or an empty string when it cannot be
    /// read. CoreAudio returns a +1 `CFStringRef` that this function releases.
    fn process_bundle_id(process: u32) -> String {
        let mut size = std::mem::size_of::<CFStringRef>() as u32;
        let mut string: CFStringRef = std::ptr::null();
        let status = unsafe {
            AudioObjectGetPropertyData(
                process,
                &address(PROPERTY_PROCESS_BUNDLE_ID, SCOPE_GLOBAL),
                0,
                std::ptr::null(),
                &mut size,
                (&mut string as *mut CFStringRef).cast::<c_void>(),
            )
        };
        if status != 0 || string.is_null() {
            return String::new();
        }
        let mut buffer: [c_char; 256] = [0; 256];
        let ok = unsafe {
            CFStringGetCString(
                string,
                buffer.as_mut_ptr(),
                buffer.len() as isize,
                CF_STRING_ENCODING_UTF8,
            )
        };
        // The property returns a reference we own.
        unsafe { CFRelease(string) };
        if ok == 0 {
            return String::new();
        }
        let bytes: Vec<u8> = buffer
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| *byte as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// True when another process (not FinalClues) is capturing from a
    /// microphone. Falls back to the device-level check when the process object
    /// list is unavailable.
    pub fn other_process_using_microphone() -> bool {
        match process_objects() {
            Some(processes) => {
                let inputs: Vec<ProcessInput> = processes
                    .into_iter()
                    .map(|process| {
                        (
                            process_pid(process),
                            process_bundle_id(process),
                            process_is_running_input(process),
                        )
                    })
                    .collect();
                any_other_process_using_microphone(&inputs)
            }
            None => input_device_running(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn other_processes_are_excluded_by_pid_and_bundle() {
            let our_pid = std::process::id() as i32;
            // Another app capturing input counts.
            assert!(any_other_process_using_microphone(&[(
                4242,
                "com.google.Chrome.helper".to_owned(),
                true,
            )]));
            // Not running input does not count.
            assert!(!any_other_process_using_microphone(&[(
                4242,
                "com.google.Chrome.helper".to_owned(),
                false,
            )]));
            // Our own audio tap is excluded by bundle id.
            assert!(!any_other_process_using_microphone(&[(
                4242,
                "com.finalclues.audio-tap".to_owned(),
                true,
            )]));
            // Our own pid is excluded even with a different bundle id.
            assert!(!any_other_process_using_microphone(&[(
                our_pid,
                "com.example.other".to_owned(),
                true,
            )]));
            // A mix counts when at least one other process is capturing.
            assert!(any_other_process_using_microphone(&[
                (our_pid, "com.example.other".to_owned(), true),
                (7, "com.finalclues.audio-tap".to_owned(), true),
                (9, "us.zoom.xos".to_owned(), true),
            ]));
            assert!(!any_other_process_using_microphone(&[]));
        }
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
    fn google_meet_dash_titles_are_recognised() {
        // Real Chrome titles: the dash may be a hyphen, an en dash or an em dash.
        assert_eq!(
            match_window("Google Chrome", "Meet – uqz-isbp-qhr"),
            Some("Google Meet")
        );
        assert_eq!(
            match_window("Google Chrome", "Meet - Weekly sync"),
            Some("Google Meet")
        );
        assert_eq!(
            match_window("Safari", "Meet — Design review"),
            Some("Google Meet")
        );
        // The meeting code alone is enough inside a browser.
        assert_eq!(match_window("Firefox", "abc-defg-hij"), Some("Google Meet"));
    }

    #[test]
    fn google_meet_dash_titles_do_not_over_match() {
        assert_eq!(
            match_window("Google Chrome", "Meeting notes - Google Docs"),
            None
        );
        assert_eq!(match_window("Safari", "Meetup"), None);
        assert_eq!(
            match_window("Google Chrome", "meet the team - Notion"),
            None
        );
        // A Zoom call is still Zoom, not Google Meet.
        assert_eq!(match_window("Google Chrome", "Zoom meeting"), Some("Zoom"));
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
