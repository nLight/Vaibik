//! The Dock icon follows the microphone, in the faceplate's own language: the status
//! LED is green when ready, red with a red halo around the push-to-talk key while the
//! microphone is live, amber while the recording is being transcribed.
//!
//! The images are rendered by `script/render_console_icons.swift`; the bundle's
//! `icon.icns` is the ready state, which macOS shows again once the app quits.

use crate::dictation::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockState {
    Idle,
    Recording,
    Busy,
}

impl DockState {
    pub fn of(snap: &Snapshot) -> Self {
        if snap.recording {
            Self::Recording
        } else if snap.busy {
            Self::Busy
        } else {
            Self::Idle
        }
    }

    fn png(self) -> &'static [u8] {
        match self {
            Self::Idle => include_bytes!("../assets/dock-idle.png"),
            Self::Recording => include_bytes!("../assets/dock-recording.png"),
            Self::Busy => include_bytes!("../assets/dock-busy.png"),
        }
    }
}

/// Brings the Dock icon in line with the microphone. Call on the main thread; it only
/// touches AppKit when the state changed.
pub fn sync() {
    static SHOWN: std::sync::Mutex<Option<DockState>> = std::sync::Mutex::new(None);
    let state = DockState::of(&crate::dictation::snapshot());
    let mut shown = SHOWN.lock().unwrap();
    if *shown != Some(state) {
        show(state);
        *shown = Some(state);
    }
}

/// Sets the Dock icon. Call on the main thread.
#[cfg(target_os = "macos")]
pub fn show(state: DockState) {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else { return };
    let data = NSData::with_bytes(state.png());
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else { return };
    // SAFETY: on the main thread, with an image that is not nil.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
}

#[cfg(not(target_os = "macos"))]
pub fn show(_state: DockState) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(recording: bool, busy: bool) -> Snapshot {
        Snapshot {
            status: String::new(),
            transcript: String::new(),
            recording,
            busy,
            insert_mode: true,
            sound: true,
            native: false,
            log: Vec::new(),
            link: None,
        }
    }

    #[test]
    fn recording_wins_over_busy() {
        // A new recording can start while the previous one is still being transcribed.
        assert_eq!(DockState::of(&snap(true, true)), DockState::Recording);
        assert_eq!(DockState::of(&snap(false, true)), DockState::Busy);
        assert_eq!(DockState::of(&snap(false, false)), DockState::Idle);
    }

    #[test]
    fn every_state_has_a_png() {
        for state in [DockState::Idle, DockState::Recording, DockState::Busy] {
            assert!(state.png().starts_with(b"\x89PNG\r\n\x1a\n"), "{state:?}");
        }
    }
}
