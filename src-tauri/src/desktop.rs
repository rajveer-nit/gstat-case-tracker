use anyhow::Result;
use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};
use gstat::{
    excel,
    history::Store,
    scheduler::{self, Scheduler},
    update, Snapshot,
};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::{path::PathBuf, sync::OnceLock};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use windows_sys::Win32::{
    System::Power::*,
    UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC},
};

static POWER: OnceLock<Scheduler> = OnceLock::new();
unsafe extern "system" fn power(_: *const c_void, event: u32, _: *const c_void) -> u32 {
    if event == PBT_APMRESUMEAUTOMATIC {
        if let Some(worker) = POWER.get() {
            worker.request("resume");
        }
    }
    0
}
struct Registration(usize);
fn subscribe(worker: Scheduler) -> Result<Registration> {
    let _ = POWER.set(worker);
    let mut params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(power),
        Context: std::ptr::null_mut(),
    };
    let mut handle = std::ptr::null_mut();
    // Windows copies the callback registration. The callback uses only process-lifetime state.
    let status = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            (&mut params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
            &mut handle,
        )
    };
    anyhow::ensure!(status == 0, "Windows resume subscription failed ({status})");
    Ok(Registration(handle as usize))
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            PowerUnregisterSuspendResumeNotification(self.0 as isize);
        }
    }
}
struct Runtime {
    path: PathBuf,
    worker: Scheduler,
    _power: Registration,
}
fn db(app: &AppHandle) -> Result<Store> {
    Store::open(&app.state::<Runtime>().path)
}
fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize, Clone)]
struct Update {
    snapshot: Snapshot,
    busy: bool,
}
#[tauri::command]
fn state(app: AppHandle) -> Result<serde_json::Value, String> {
    let db = db(&app).map_err(message)?;
    Ok(serde_json::json!({
        "snapshot":scheduler::cached(&db).map_err(message)?,
        "busy":app.state::<Runtime>().worker.busy(),
        "preferences":db.get("preferences").map_err(message)?,
        "autostart":app.state::<AutoLaunch>().is_enabled().unwrap_or(false)
    }))
}
#[tauri::command]
fn save_preferences(app: AppHandle, preferences: String) -> Result<(), String> {
    db(&app)
        .and_then(|db| db.set("preferences", &preferences))
        .map_err(message)
}
#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    let manager = app.state::<AutoLaunch>();
    if enabled {
        manager.enable()
    } else {
        manager.disable()
    }
    .map_err(message)
}
#[tauri::command]
fn refresh(app: AppHandle) {
    app.state::<Runtime>().worker.request("manual")
}
#[tauri::command]
async fn download(snapshot: Snapshot) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Excel", &["xlsx"])
            .set_file_name("GSTAT.xlsx")
            .save_file()
        else {
            return Ok(false);
        };
        excel::write(&snapshot, &path).map_err(message)?;
        Ok(true)
    })
    .await
    .map_err(message)?
}
#[tauri::command]
async fn import_rules(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Signed rules", &["json"])
            .pick_file()
        else {
            return Ok(false);
        };
        let raw = update::read(std::fs::File::open(path).map_err(message)?).map_err(message)?;
        app.state::<Runtime>().worker.import(raw).map_err(message)?;
        Ok(true)
    })
    .await
    .map_err(message)?
}
#[tauri::command]
fn close_widget(window: WebviewWindow) -> Result<(), String> {
    window.close().map_err(message)
}
#[tauri::command]
fn toggle_expand(window: WebviewWindow) -> Result<(), String> {
    if window.is_maximized().map_err(message)? {
        window.unmaximize()
    } else {
        window.maximize()
    }
    .map_err(message)
}

#[derive(Serialize, Deserialize)]
struct Bounds {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
}
fn save_bounds(w: &WebviewWindow) -> Result<()> {
    if w.is_minimized()? {
        return Ok(());
    }
    let db = db(w.app_handle())?;
    let expanded = w.is_maximized()?;
    db.set("expanded", if expanded { "yes" } else { "no" })?;
    if !expanded {
        let p = w.outer_position()?;
        let size = w.outer_size()?.to_logical::<f64>(w.scale_factor()?);
        db.set(
            "bounds",
            &serde_json::to_string(&Bounds {
                x: p.x,
                y: p.y,
                width: size.width,
                height: size.height,
            })?,
        )?;
    }
    Ok(())
}
fn show(app: &AppHandle) -> Result<()> {
    if let Some(w) = app.get_webview_window("main") {
        w.unminimize()?;
        w.show()?;
        w.set_focus()?;
        return Ok(());
    }
    let db = db(app)?;
    let saved = db
        .get("bounds")?
        .and_then(|s| serde_json::from_str::<Bounds>(&s).ok());
    let monitor = match &saved {
        Some(b) => app.monitor_from_point(b.x as f64, b.y as f64)?,
        None => None,
    }
    .or(app.primary_monitor()?)
    .ok_or_else(|| anyhow::anyhow!("No display"))?;
    let work = monitor.work_area();
    let s = monitor.scale_factor();
    let b = saved.unwrap_or(Bounds {
        x: work.position.x + (24. * s) as i32,
        y: work.position.y + (24. * s) as i32,
        width: 630.,
        height: 530.,
    });
    let width = ((b.width.max(500.) * s).round() as u32).min(work.size.width);
    let height = ((b.height.max(340.) * s).round() as u32).min(work.size.height);
    let x = b.x.clamp(
        work.position.x,
        work.position.x + (work.size.width - width) as i32,
    );
    let y = b.y.clamp(
        work.position.y,
        work.position.y + (work.size.height - height) as i32,
    );
    let w = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("GSTAT Case Tracker")
        .visible(false)
        .decorations(false)
        .min_inner_size(500., 340.)
        .inner_size(630., 530.)
        .build()?;
    w.set_position(PhysicalPosition::new(x, y))?;
    w.set_size(PhysicalSize::new(width, height))?;
    if db.get("expanded")?.as_deref() == Some("yes") {
        w.maximize()?
    }
    w.show()?;
    db.set("visible", "yes")?;
    let handle = app.clone();
    w.on_window_event(move |event| {
        if let Some(w) = handle.get_webview_window("main") {
            match event {
                WindowEvent::CloseRequested { .. } => {
                    let _ = save_bounds(&w);
                    let _ = self::db(&handle).and_then(|d| d.set("visible", "no"));
                }
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                    let _ = save_bounds(&w);
                }
                _ => {}
            }
        }
    });
    Ok(())
}
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            let _ = show(app);
        }))
        .invoke_handler(tauri::generate_handler![
            state,
            save_preferences,
            set_autostart,
            refresh,
            download,
            import_rules,
            close_widget,
            toggle_expand
        ])
        .setup(|app| {
            let dir = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("history.sqlite");
            let db = Store::open(&path)?;
            // Even an elevated first launch belongs to the current Windows profile.
            let startup = AutoLaunchBuilder::new()
                .set_app_name("GSTAT Case Tracker")
                .set_app_path(&std::env::current_exe()?.display().to_string())
                .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
                .set_args(&["--signin"])
                .build()?;
            app.manage(startup);
            if db.get("initialized")?.is_none() && app.state::<AutoLaunch>().enable().is_ok() {
                db.set("initialized", "yes")?;
            }
            let handle = app.handle().clone();
            let worker = Scheduler::start(path.clone(), move |snapshot, busy| {
                if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.emit("update", Update { snapshot, busy });
                }
            });
            let registration = subscribe(worker.clone())?;
            app.manage(Runtime {
                path,
                worker,
                _power: registration,
            });
            let open = MenuItem::with_id(app, "open", "Open watchlist", true, None::<&str>)?;
            let refresh_item = MenuItem::with_id(app, "refresh", "Refresh", true, None::<&str>)?;
            let exit = MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &refresh_item, &exit])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("GSTAT Case Tracker")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "open" => {
                        let _ = show(app);
                    }
                    "refresh" => app.state::<Runtime>().worker.request("manual"),
                    "exit" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = save_bounds(&w);
                        }
                        app.exit(0)
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        let _ = show(tray.app_handle());
                    }
                })
                .build(app)?;
            if !std::env::args().any(|arg| arg == "--signin")
                || db.get("visible")?.as_deref() != Some("no")
            {
                show(app.handle())?
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("GSTAT startup failed")
        .run(|_, event| {
            if let RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit()
            }
        })
}
