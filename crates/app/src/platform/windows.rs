//! The icon of the window: in its title bar, in the taskbar and in Alt+Tab. winit gives a window
//! none by itself, and iced can only set the small one.

use std::ptr;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON,
    SendMessageW, WM_SETICON,
};

/// The number that `bins/desktop/build.rs` gives the icon in the program.
const ICON: usize = 1;

/// Does nothing in a program without the icon, such as a test.
pub fn show_icon(window: &(impl HasWindowHandle + ?Sized)) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let window = ptr::with_exposed_provenance_mut(handle.hwnd.get().cast_unsigned());
    // SAFETY: the window is open while its handle is borrowed. The number stands for a name, as
    // `MAKEINTRESOURCE` does. The icons stay until the program ends, like the window.
    unsafe {
        let dpi = GetDpiForWindow(window);
        let program = GetModuleHandleW(ptr::null());
        for (kind, width) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetricsForDpi(width, dpi);
            let name = ptr::without_provenance(ICON);
            let icon = LoadImageW(program, name, IMAGE_ICON, size, size, LR_DEFAULTCOLOR);
            if !icon.is_null() {
                SendMessageW(
                    window,
                    WM_SETICON,
                    kind as usize,
                    icon.expose_provenance().cast_signed(),
                );
            }
        }
    }
}
