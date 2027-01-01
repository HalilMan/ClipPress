use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::UI::WindowsAndMessaging::MB_OK;

/// Plays a subtle native Windows confirmation chime.
pub fn play_success_chime() {
    // SAFETY: `MessageBeep` with `MB_OK` is a stateless Win32 audio notification call.
    unsafe {
        MessageBeep(MB_OK);
    }
}
