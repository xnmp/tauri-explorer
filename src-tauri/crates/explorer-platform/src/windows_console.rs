//! Console attachment for headless command-line modes (#1687, #2036).

/// Release Windows builds use the GUI subsystem and start without a console;
/// borrow the launching terminal's so the report is visible there. A
/// redirected stdout is already a valid handle and is left alone.
pub fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: plain Win32 call without pointers; failure (no parent console,
    // or one already attached) leaves the process as it was.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
