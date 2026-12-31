//! Place the widget immediately above the desktop icons, even when Explorer
//! raises the desktop for Win+D. HWND_BOTTOM would put it behind Explorer.
use super::{Ordering, Runtime};
use std::{
    ptr::null_mut,
    sync::{
        mpsc::{channel, sync_channel, RecvTimeoutError, SyncSender},
        Arc, Mutex, Weak,
    },
    time::Duration,
};
use tauri::{Manager, WebviewWindow};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            WindowsAndMessaging::*,
        },
    },
};

// Only the compact desktop window opts out of DWM transitions. Failure is
// cosmetic and must never prevent opening the watchlist.
pub(super) fn suppress_transitions(w: &WebviewWindow, disabled: bool) {
    if let Ok(hwnd) = w.hwnd() {
        let flag = i32::from(disabled);
        // SAFETY: DWM reads this four-byte BOOL synchronously.
        unsafe {
            DwmSetWindowAttribute(
                hwnd.0,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&flag as *const i32).cast(),
                std::mem::size_of_val(&flag) as u32,
            );
        }
    }
}

// One compact window per process. A weak sender lets its watcher exit on
// close. We need only a wake-up, never the other window's identity.
static WAKE: Mutex<Weak<SyncSender<()>>> = Mutex::new(Weak::new());
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if let Ok(slot) = WAKE.try_lock() {
        if let Some(tx) = slot.upgrade() {
            let _ = tx.try_send(());
        }
    }
}

pub(super) struct Foreground(HWINEVENTHOOK);
impl Foreground {
    pub(super) fn listen() -> Self {
        // Out-of-context callbacks are delivered on Tauri's message thread.
        // If registration fails, the periodic check still handles Win+D.
        Self(unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        })
    }
}
impl Drop for Foreground {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                UnhookWinEvent(self.0);
            }
        }
    }
}

// Run on the window thread. Keep at most one pending check, including when
// the app is busy. Dropping the window listener also disconnects the timer.
pub(super) fn watch(window: &WebviewWindow) -> std::io::Result<Arc<SyncSender<()>>> {
    let (tx, rx) = sync_channel(1);
    let wake = Arc::new(tx);
    *WAKE.lock().unwrap() = Arc::downgrade(&wake);
    let app = window.app_handle().clone();
    std::thread::Builder::new()
        .name("desktop-order".into())
        .spawn(move || {
            let mut followups = 0u8;
            loop {
                // Explorer may finish reordering after its foreground event.
                // Check immediately, then briefly during the transition.
                let delay = if followups > 0 { 8 } else { 250 };
                match rx.recv_timeout(Duration::from_millis(delay)) {
                    Ok(()) => followups = 8,
                    Err(RecvTimeoutError::Timeout) => followups = followups.saturating_sub(1),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                let (done, ack) = channel();
                let handle = app.clone();
                if app
                    .run_on_main_thread(move || {
                        if let Some(w) = handle.get_webview_window("main") {
                            if !handle.state::<Runtime>().pinned.load(Ordering::Relaxed) {
                                if let Ok(hwnd) = w.hwnd() {
                                    place(hwnd.0);
                                }
                            }
                            let _ = done.send(());
                        }
                    })
                    .is_err()
                    || ack.recv().is_err()
                {
                    break;
                }
            }
        })?;
    Ok(wake)
}

fn icons_host() -> HWND {
    // Re-resolve after Explorer restarts. Newer shells host the icon view
    // directly under Progman, older layouts use a top-level WorkerW.
    unsafe {
        let mut host = GetShellWindow();
        if host.is_null() {
            return null_mut();
        }
        let mut worker = null_mut();
        for _ in 0..64 {
            if IsWindowVisible(host) != 0
                && !FindWindowExW(host, null_mut(), w!("SHELLDLL_DefView"), null_mut()).is_null()
            {
                return host;
            }
            worker = FindWindowExW(null_mut(), worker, w!("WorkerW"), null_mut());
            if worker.is_null() {
                break;
            }
            host = worker;
        }
    }
    null_mut()
}

fn should_place(visible: bool, focused: bool, minimized: bool, expanded: bool) -> bool {
    visible && !focused && !minimized && !expanded
}

fn place(widget: HWND) {
    // All handles are borrowed for this check only. Never activate, resize,
    // reparent or write to Explorer. Only reposition our own live window.
    unsafe {
        if !should_place(
            IsWindowVisible(widget) != 0,
            GetForegroundWindow() == widget,
            IsIconic(widget) != 0,
            IsZoomed(widget) != 0,
        ) {
            return;
        }
        place_above(widget, icons_host());
    }
}

fn place_above(widget: HWND, host: HWND) {
    unsafe {
        if host.is_null() || GetWindow(widget, GW_HWNDNEXT) == host {
            return;
        }
        // SetWindowPos inserts *below* its anchor. Never follow a topmost
        // anchor directly, which could accidentally promote the widget.
        let above = GetWindow(host, GW_HWNDPREV);
        if above == widget {
            return;
        }
        let anchor =
            if above.is_null() || GetWindowLongW(above, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 {
                HWND_TOP
            } else {
                above
            };
        SetWindowPos(
            widget,
            anchor,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

#[test]
fn only_background_compact_widgets_follow_the_desktop() {
    assert!(should_place(true, false, false, false));
    assert!(!should_place(false, false, false, false));
    assert!(!should_place(true, true, false, false));
    assert!(!should_place(true, false, true, false));
    assert!(!should_place(true, false, false, true));
}

#[test]
fn follows_a_raised_and_restored_desktop() {
    // Real Win32 sibling ordering inside a hidden parent. No interaction
    // with the user's desktop, other applications or keyboard.
    unsafe {
        let create = |parent: HWND| {
            let style = if parent.is_null() { WS_POPUP } else { WS_CHILD };
            let w = CreateWindowExW(
                0,
                w!("STATIC"),
                null_mut(),
                style,
                0,
                0,
                1,
                1,
                parent,
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!w.is_null());
            w
        };
        let parent = create(null_mut());
        let desktop = create(parent);
        let widget = create(parent);
        let app = create(parent);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        for pos in [HWND_BOTTOM, HWND_TOP, HWND_BOTTOM] {
            assert_ne!(SetWindowPos(desktop, pos, 0, 0, 0, 0, flags), 0);
            place_above(widget, desktop);
            assert_eq!(GetWindow(widget, GW_HWNDNEXT), desktop);
            let first = if pos == HWND_TOP { widget } else { app };
            assert_eq!(GetWindow(parent, GW_CHILD), first);
        }
        DestroyWindow(parent);
    }
}

#[test]
#[ignore = "requires an interactive Windows Explorer desktop"]
fn detects_running_explorer() {
    assert!(!icons_host().is_null());
    let registration = Foreground::listen();
    assert!(!registration.0.is_null());
}

#[test]
fn foreground_events_wake_the_watcher_without_building_a_queue() {
    let (tx, rx) = sync_channel(1);
    let wake = Arc::new(tx);
    *WAKE.lock().unwrap() = Arc::downgrade(&wake);
    for _ in 0..3 {
        unsafe { foreground(null_mut(), EVENT_SYSTEM_FOREGROUND, null_mut(), 0, 0, 0, 0) };
    }
    assert!(rx.try_recv().is_ok());
    assert!(rx.try_recv().is_err());
    drop(wake);
    assert_eq!(rx.recv(), Err(std::sync::mpsc::RecvError));
}
