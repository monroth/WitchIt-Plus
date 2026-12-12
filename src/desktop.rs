// The window's app id on Linux (its WM_CLASS): a shortcut's StartupWMClass names it, so the taskbar groups the window
// under the shortcut. The launcher writes nothing into the system itself (user 12-11: adding itself to the menu at each
// start was unasked); a shortcut is made by hand.
pub const APP_ID: &str = "witchit-plus";
