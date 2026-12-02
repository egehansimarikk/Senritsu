//! Cross-platform System Tray icon & menu integration (Linux AppIndicator / Windows Shell_NotifyIcon).
//!
//! Runs on a dedicated background thread and gracefully degrades to a no-op if a desktop tray
//! daemon is unavailable (e.g. headless CI or minimal window manager).

use senritsu_core::brand;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use tracing::{debug, warn};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconImage, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

/// Actions triggered by the user from the OS system tray icon or context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    PlayPause,
    Next,
    ToggleMiniPlayer,
    ToggleShowHide,
    Quit,
}

/// Non-blocking bridge to the background system tray thread.
pub struct TrayBridge {
    rx: Receiver<TrayCommand>,
}

impl TrayBridge {
    /// Spawns the OS system tray on a dedicated thread. Never panics or blocks the UI thread.
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("senritsu-tray".into())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| run_tray_thread(tx)));
            });
        Self { rx }
    }

    /// Drains all pending tray menu / click commands without blocking.
    pub fn poll_commands(&self) -> Vec<TrayCommand> {
        let mut cmds = Vec::new();
        while let Ok(cmd) = self.rx.try_recv() {
            cmds.push(cmd);
        }
        cmds
    }
}

fn run_tray_thread(tx: Sender<TrayCommand>) {
    #[cfg(target_os = "linux")]
    {
        if gtk::init().is_err() {
            warn!("GTK init unavailable for system tray; continuing without tray icon");
            return;
        }
    }

    let menu = Menu::new();
    let item_play = MenuItem::new("Play / Pause", true, None);
    let item_next = MenuItem::new("Next Track", true, None);
    let item_mini = MenuItem::new("Mini-Player", true, None);
    let item_toggle = MenuItem::new("Show / Hide", true, None);
    let item_quit = MenuItem::new("Quit Senritsu", true, None);

    let play_id = item_play.id().clone();
    let next_id = item_next.id().clone();
    let mini_id = item_mini.id().clone();
    let toggle_id = item_toggle.id().clone();
    let quit_id = item_quit.id().clone();

    let _ = menu.append(&item_play);
    let _ = menu.append(&item_next);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_mini);
    let _ = menu.append(&item_toggle);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_quit);

    let rgba = brand::generate_window_icon_rgba(32);
    let icon = match TrayIconImage::from_rgba(rgba, 32, 32) {
        Ok(i) => i,
        Err(err) => {
            warn!(?err, "Failed to build tray icon image");
            return;
        }
    };

    let _tray = match TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Senritsu (旋律)")
        .with_icon(icon)
        .build()
    {
        Ok(t) => {
            debug!("Initialized OS system tray icon");
            t
        }
        Err(err) => {
            warn!(?err, "System tray unavailable in current desktop session");
            return;
        }
    };

    // Forward menu & tray click events from background listener thread so GTK/Win32 loop stays free.
    let tx_events = tx.clone();
    let _ = thread::Builder::new()
        .name("senritsu-tray-events".into())
        .spawn(move || {
            let menu_rx = MenuEvent::receiver();
            let icon_rx = TrayIconEvent::receiver();
            loop {
                while let Ok(ev) = menu_rx.try_recv() {
                    let cmd = if ev.id == play_id {
                        Some(TrayCommand::PlayPause)
                    } else if ev.id == next_id {
                        Some(TrayCommand::Next)
                    } else if ev.id == mini_id {
                        Some(TrayCommand::ToggleMiniPlayer)
                    } else if ev.id == toggle_id {
                        Some(TrayCommand::ToggleShowHide)
                    } else if ev.id == quit_id {
                        Some(TrayCommand::Quit)
                    } else {
                        None
                    };
                    if let Some(c) = cmd
                        && tx_events.send(c).is_err()
                    {
                        return;
                    }
                }

                while let Ok(ev) = icon_rx.try_recv() {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                        && tx_events.send(TrayCommand::ToggleShowHide).is_err()
                    {
                        return;
                    }
                }

                thread::sleep(std::time::Duration::from_millis(80));
            }
        });

    #[cfg(target_os = "linux")]
    {
        gtk::main();
    }

    #[cfg(target_os = "windows")]
    {
        // Pump Win32 message queue on this dedicated tray thread so Shell_NotifyIcon & popup menu work.
        #[repr(C)]
        struct Msg {
            hwnd: *mut std::ffi::c_void,
            message: u32,
            wparam: usize,
            lparam: isize,
            time: u32,
            pt_x: i32,
            pt_y: i32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetMessageW(msg: *mut Msg, hwnd: *mut std::ffi::c_void, min: u32, max: u32) -> i32;
            fn TranslateMessage(msg: *const Msg) -> i32;
            fn DispatchMessageW(msg: *const Msg) -> isize;
        }
        let mut msg = Msg {
            hwnd: std::ptr::null_mut(),
            message: 0,
            wparam: 0,
            lparam: 0,
            time: 0,
            pt_x: 0,
            pt_y: 0,
        };
        while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
