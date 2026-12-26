use std::{
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering},
};

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::COLOR_WINDOW,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetDlgItem,
            GetWindowRect, LoadCursorW, MoveWindow, RegisterClassExW, SetForegroundWindow,
            ShowWindow, CW_USEDEFAULT, IDC_ARROW, SW_HIDE, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_SIZE,
            WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};
use wry::raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};

use crate::platform::logging;

const WINDOW_CLASS: &str = "FeedlessAuthWindow";
const TOOLBAR_CLASS: &str = "FeedlessAuthToolbar";
const CONTENT_CLASS: &str = "FeedlessAuthContent";
const TOOLBAR_ID: usize = 101;
const CONTENT_ID: usize = 102;
const TOOLBAR_HEIGHT: f64 = 54.0;
const WINDOW_WIDTH: f64 = 520.0;
const WINDOW_HEIGHT: f64 = 700.0;

static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_DESTROY {
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_CLOSE => {
                CLOSE_REQUESTED.store(true, Ordering::Release);
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_SIZE => {
                layout(hwnd);
                0
            }
            WM_DESTROY => 0,
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn layout(hwnd: HWND) {
    unsafe {
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client) == 0 {
            return;
        }
        let width = (client.right - client.left).max(0);
        let height = (client.bottom - client.top).max(0);
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 };
        let bar = ((TOOLBAR_HEIGHT * scale).round() as i32).min(height);
        let toolbar = GetDlgItem(hwnd, TOOLBAR_ID as i32);
        if !toolbar.is_null() {
            MoveWindow(toolbar, 0, 0, width, bar, 1);
        }
        let content = GetDlgItem(hwnd, CONTENT_ID as i32);
        if !content.is_null() {
            MoveWindow(content, 0, bar, width, (height - bar).max(0), 1);
        }
    }
}

unsafe fn register_classes(instance: HINSTANCE) {
    unsafe {
        let window_class = wide(WINDOW_CLASS);
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: windows_sys::Win32::UI::WindowsAndMessaging::CS_HREDRAW
                | windows_sys::Win32::UI::WindowsAndMessaging::CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW as usize + 1) as _,
            lpszMenuName: std::ptr::null(),
            lpszClassName: window_class.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&class);
        for name in [TOOLBAR_CLASS, CONTENT_CLASS] {
            let host_class = wide(name);
            let host = WNDCLASSEXW {
                lpfnWndProc: Some(host_proc),
                lpszClassName: host_class.as_ptr(),
                ..class
            };
            RegisterClassExW(&host);
        }
    }
}

pub(crate) struct HostWindow(pub(crate) HWND);

impl HasWindowHandle for HostWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = std::num::NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
        let handle = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

pub(crate) struct AuthWindow {
    hwnd: HWND,
}

impl AuthWindow {
    pub(crate) fn open(owner: HWND, title: &str) -> Option<Self> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            register_classes(instance);
            CLOSE_REQUESTED.store(false, Ordering::Release);
            let dpi = GetDpiForWindow(owner);
            let scale = if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 };
            let width = (WINDOW_WIDTH * scale).round() as i32;
            let height = (WINDOW_HEIGHT * scale).round() as i32;
            let mut owner_rect = RECT::default();
            let (x, y) = if !owner.is_null() && GetWindowRect(owner, &mut owner_rect) != 0 {
                (
                    owner_rect.left + ((owner_rect.right - owner_rect.left) - width) / 2,
                    owner_rect.top + ((owner_rect.bottom - owner_rect.top) - height) / 2,
                )
            } else {
                (CW_USEDEFAULT, CW_USEDEFAULT)
            };
            let window_class = wide(WINDOW_CLASS);
            let title_wide = wide(title);
            let hwnd = CreateWindowExW(
                0,
                window_class.as_ptr(),
                title_wide.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                x,
                y,
                width,
                height,
                owner,
                null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                logging::error(format!(
                    "auth window failed stage=create_window {}",
                    logging::io_error(&std::io::Error::last_os_error())
                ));
                return None;
            }
            for (class, id) in [(TOOLBAR_CLASS, TOOLBAR_ID), (CONTENT_CLASS, CONTENT_ID)] {
                let host_class = wide(class);
                let host = CreateWindowExW(
                    0,
                    host_class.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
                    0,
                    0,
                    1,
                    1,
                    hwnd,
                    id as _,
                    instance,
                    std::ptr::null(),
                );
                if host.is_null() {
                    logging::error(format!(
                        "auth window failed stage=create_host class={class} {}",
                        logging::io_error(&std::io::Error::last_os_error())
                    ));
                    DestroyWindow(hwnd);
                    return None;
                }
            }
            layout(hwnd);
            Some(Self { hwnd })
        }
    }

    pub(crate) fn toolbar(&self) -> HostWindow {
        HostWindow(unsafe { GetDlgItem(self.hwnd, TOOLBAR_ID as i32) })
    }

    pub(crate) fn content(&self) -> HostWindow {
        HostWindow(unsafe { GetDlgItem(self.hwnd, CONTENT_ID as i32) })
    }

    pub(crate) fn show(&self) {
        unsafe {
            ShowWindow(self.hwnd, SW_SHOW);
            SetForegroundWindow(self.hwnd);
        }
    }

    pub(crate) fn close_requested(&self) -> bool {
        CLOSE_REQUESTED.load(Ordering::Acquire)
    }
}

impl Drop for AuthWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}
