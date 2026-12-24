//! What text boxes need of the operating system that softer_gui does not pass on.

use super::text_edit::Action;

/// A menu item: its text and shortcut with a tab between, whether it can be chosen, what it does.
pub type MenuItem = (&'static str, bool, Action);
/// The line between two groups of a menu. Its action is never taken.
pub const SEPARATOR: MenuItem = ("", false, Action::SelectAll);

#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(target_os = "windows")]
mod windows {
    use super::{Action, MenuItem};
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};

    pub type Handle = *mut c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowExW(parent: Handle, after: Handle, class: *const u16, title: *const u16) -> Handle;
        fn GetWindowThreadProcessId(window: Handle, process: *mut u32) -> u32;
        fn GetClassLongPtrW(window: Handle, index: i32) -> usize;
        fn SetClassLongPtrW(window: Handle, index: i32, value: isize) -> usize;
        fn GetKeyboardLayout(thread: u32) -> Handle;
        fn MapVirtualKeyExW(code: u32, map: u32, layout: Handle) -> u32;
        fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
        fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
        fn CallWindowProcW(proc: isize, window: Handle, message: u32, w: usize, l: isize) -> isize;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn SendMessageW(window: Handle, message: u32, w: usize, l: isize) -> isize;
        fn CreatePopupMenu() -> Handle;
        fn AppendMenuW(menu: Handle, flags: u32, id: usize, text: *const u16) -> i32;
        fn DestroyMenu(menu: Handle) -> i32;
        fn TrackPopupMenuEx(menu: Handle, flags: u32, x: i32, y: i32, window: Handle, avoid: *const c_void) -> i32;
        fn ClientToScreen(window: Handle, point: *mut [i32; 2]) -> i32;
        fn GetForegroundWindow() -> Handle;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

    /// softer_gui's window in this process, or null.
    fn window() -> Handle {
        let class = wide("softer_gui_window");
        let mut window = null_mut();
        loop {
            window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), std::ptr::null()) };
            let mut process = 0;
            if window.is_null() { return window; }
            unsafe { GetWindowThreadProcessId(window, &mut process) };
            if process == std::process::id() { return window; }
        }
    }

    /// softer_gui 7.0.0 asks Windows to report the second press of a double click as a message of
    /// its own, then drops that message. Without the asking it comes as a press like any other.
    pub fn see_every_press() {
        const GCL_STYLE: i32 = -26;
        const CS_DBLCLKS: usize = 8;
        let window = window();
        if window.is_null() { return; }
        unsafe { SetClassLongPtrW(window, GCL_STYLE, (GetClassLongPtrW(window, GCL_STYLE) & !CS_DBLCLKS) as isize) };
    }

    pub fn clipboard_has_text() -> bool {
        const CF_UNICODETEXT: u32 = 13;
        unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 }
    }

    /// The message `text_menu` sends the window, and the window's own procedure under `show_menu`.
    static SHOW_MENU: AtomicU32 = AtomicU32::new(0);
    static WINDOW_PROC: AtomicIsize = AtomicIsize::new(0);

    /// Only the thread that made a window can open a menu on it, and that is softer_gui's, so the
    /// window's messages come through here for the one that asks for a menu.
    unsafe extern "system" fn show_menu(window: Handle, message: u32, w: usize, l: isize) -> isize {
        const TPM_RIGHTBUTTON_NONOTIFY_RETURNCMD: u32 = 0x2 | 0x80 | 0x100;
        const WM_SETFOCUS: u32 = 7;
        const WM_KILLFOCUS: u32 = 8;
        let proc = WINDOW_PROC.load(Relaxed);
        unsafe {
            if message != SHOW_MENU.load(Relaxed) { return CallWindowProcW(proc, window, message, w, l); }
            let mut at = [l as i32, (l >> 32) as i32];
            ClientToScreen(window, &mut at);
            let chosen = TrackPopupMenuEx(w as Handle, TPM_RIGHTBUTTON_NONOTIFY_RETURNCMD, at[0], at[1], window, std::ptr::null());
            // The menu took the release of any key let go while it was open. Losing the focus
            // lets go of them all.
            if GetForegroundWindow() == window {
                CallWindowProcW(proc, window, WM_KILLFOCUS, 0, 0);
                CallWindowProcW(proc, window, WM_SETFOCUS, 0, 0);
            }
            chosen as isize
        }
    }

    /// Opens Windows' own menu at a point in the window and waits for a choice or a dismissal.
    pub fn text_menu(at: (isize, isize), items: &[MenuItem]) -> Option<Action> {
        const MF_GRAYED: u32 = 1;
        const MF_SEPARATOR: u32 = 0x800;
        const GWLP_WNDPROC: i32 = -4;
        let window = window();
        if window.is_null() { return None; }
        unsafe {
            if SHOW_MENU.load(Relaxed) == 0 {
                let message = RegisterWindowMessageW(wide("crosslink_wallet_show_menu").as_ptr());
                if message == 0 { return None; }
                WINDOW_PROC.store(GetWindowLongPtrW(window, GWLP_WNDPROC), Relaxed);
                SHOW_MENU.store(message, Relaxed);
                SetWindowLongPtrW(window, GWLP_WNDPROC, show_menu as *const () as isize);
            }
            let menu = CreatePopupMenu();
            for (i, (text, enabled, _)) in items.iter().enumerate() {
                let flags = if text.is_empty() { MF_SEPARATOR } else if *enabled { 0 } else { MF_GRAYED };
                AppendMenuW(menu, flags, i + 1, wide(text).as_ptr());
            }
            let chosen = SendMessageW(window, SHOW_MENU.load(Relaxed), menu as usize, at.0 as u32 as isize | at.1 << 32);
            DestroyMenu(menu);
            items.get((chosen as usize).wrapping_sub(1)).map(|item| item.2)
        }
    }

    /// softer_gui names keys by their place on a US keyboard. This is the key as the person's
    /// layout letters it, so that Ctrl+Z is undo on a German keyboard, where Y has its place.
    pub fn layout_key(key: u32) -> u32 {
        const SCAN_CODE_TO_KEY: u32 = 1;
        /// The place of each letter, A to Z.
        const PLACES: [u32; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
        // The rows of letters, where a key's number here is also its scan code.
        if !matches!(key, 16..=27 | 30..=40 | 44..=53) { return key; }
        // The layout belongs to the window's thread, which is softer_gui's.
        let letter = unsafe { MapVirtualKeyExW(key, SCAN_CODE_TO_KEY, GetKeyboardLayout(GetWindowThreadProcessId(window(), null_mut()))) };
        match letter { 0x41..=0x5a => PLACES[letter as usize - 0x41], _ => 0 }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn see_every_press() {}
#[cfg(not(target_os = "windows"))]
pub fn layout_key(key: u32) -> u32 { key }
#[cfg(not(target_os = "windows"))]
pub fn clipboard_has_text() -> bool { false }
/// macOS has a menu of its own that needs the main thread, and Linux has none without a toolkit.
#[cfg(not(target_os = "windows"))]
pub fn text_menu(_: (isize, isize), _: &[MenuItem]) -> Option<Action> { None }
