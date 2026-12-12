//! How long the user has been idle. Reading this needs no permission.

/// Seconds since the last mouse movement or key press, system wide.
pub fn seconds_since_input() -> f64 {
    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
        let since = |kind| {
            CGEventSource::seconds_since_last_event_type(
                CGEventSourceStateID::CombinedSessionState,
                kind,
            )
        };
        since(CGEventType::MouseMoved).min(since(CGEventType::KeyDown))
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::SystemInformation::GetTickCount;
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a valid, correctly sized LASTINPUTINFO that the
        // call fills in, and GetTickCount takes no arguments.
        let ok = unsafe { GetLastInputInfo(&mut info).as_bool() };
        if !ok {
            return f64::MAX;
        }
        // Both tick counts are u32 milliseconds since boot and wrap together.
        let now = unsafe { GetTickCount() };
        f64::from(now.wrapping_sub(info.dwTime)) / 1000.0
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        f64::MAX
    }
}
