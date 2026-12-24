//! What text boxes need of the operating system that softer_gui does not pass on.

#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    pub type Handle = *mut c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowExW(parent: Handle, after: Handle, class: *const u16, title: *const u16) -> Handle;
        fn GetWindowThreadProcessId(window: Handle, process: *mut u32) -> u32;
        fn GetClassLongPtrW(window: Handle, index: i32) -> usize;
        fn SetClassLongPtrW(window: Handle, index: i32, value: isize) -> usize;
        fn GetKeyboardLayout(thread: u32) -> Handle;
        fn MapVirtualKeyExW(code: u32, map: u32, layout: Handle) -> u32;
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
