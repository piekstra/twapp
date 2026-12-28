//! What macOS tells any program about the user's whereabouts, without a
//! permission: how long the keyboard and mouse have been idle, whether the
//! screen is locked, and whether the display sleeps.

use crate::cli::presence::Signals;

/// The signals now, but for Remote Control, which the window knows from the
/// sessions' transcripts.
#[cfg(target_os = "macos")]
pub fn signals() -> Signals {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
        fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayIsAsleep(display: u32) -> u32;
    }
    /// kCGEventSourceStateHIDSystemState: the hardware, not a program's events.
    const HARDWARE: i32 = 1;
    /// kCGAnyInputEventType.
    const ANY_INPUT: u32 = !0;

    // SAFETY: plain calls without arguments to keep alive; the dictionary is
    // a copy this function owns, or null outside a login session.
    let (idle, display_asleep, session) = unsafe {
        let session = CGSessionCopyCurrentDictionary();
        (
            CGEventSourceSecondsSinceLastEventType(HARDWARE, ANY_INPUT),
            CGDisplayIsAsleep(CGMainDisplayID()) != 0,
            (!session.is_null()).then(|| CFDictionary::<CFString, CFType>::wrap_under_create_rule(session)),
        )
    };
    let flag = |name: &str| {
        let value = session.as_ref()?.find(CFString::new(name))?;
        value
            .downcast::<CFBoolean>()
            .map(bool::from)
            .or_else(|| value.downcast::<CFNumber>().and_then(|n| n.to_i64()).map(|n| n != 0))
    };
    Signals {
        idle: std::time::Duration::try_from_secs_f64(idle).ok(),
        // Named only while locked. Off the console, another user has the screen.
        locked: flag("CGSSessionScreenIsLocked") == Some(true) || flag("kCGSSessionOnConsoleKey") != Some(true),
        display_asleep,
        remote_prompt: None,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn signals() -> Signals {
    Signals::default()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    /// `cargo test live_presence -- --ignored --nocapture` prints what this
    /// Mac says now.
    #[test]
    #[ignore]
    fn live_presence() {
        println!("{:?}", super::signals());
    }
}
