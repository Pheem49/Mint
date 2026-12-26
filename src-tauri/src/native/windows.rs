use crate::native::capture::reset_live_translate_interaction;
use serde::Serialize;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
/// Includes the transparent margin the panel's shadow is drawn in (`spotlight.css`).
const SPOTLIGHT_WIDTH: f64 = 692.0;

pub fn open_desktop_window(app: &AppHandle, kind: &str) -> Result<(), String> {
    let (label, route, width, height, always_on_top, skip_taskbar) = match kind {
        "spotlight" => ("spotlight", "spotlight", SPOTLIGHT_WIDTH, 102.0, true, true),
        "widget" => ("widget", "widget", 150.0, 150.0, true, true),
        "screen-picker" => ("screen-picker", "screen-picker", 1280.0, 800.0, true, true),
        "live-translate-controls" => (
            "live-translate-controls",
            "live-translate-controls",
            880.0,
            76.0,
            true,
            true,
        ),
        other => return Err(format!("unsupported desktop window '{other}'")),
    };

    if let Some(window) = app.get_webview_window(label) {
        if kind == "spotlight" {
            position_spotlight(app, &window);
            return show_with_keyboard(&window);
        }
        window.show().map_err(|error| error.to_string())?;
        window.set_focus().map_err(|error| error.to_string())?;
        return Ok(());
    }

    let url = WebviewUrl::App(format!("index.html#/{route}").into());
    let mut builder = WebviewWindowBuilder::new(app, label, url)
        .title(format!("Mint {kind}"))
        .inner_size(width, height)
        .decorations(false)
        .transparent(true)
        .always_on_top(always_on_top)
        .skip_taskbar(skip_taskbar);
    if kind == "screen-picker" {
        builder = builder.fullscreen(true);
    }
    if kind == "spotlight" {
        builder = builder.visible(false);
    }
    let window = builder.build().map_err(|error| error.to_string())?;
    if kind == "spotlight" {
        position_spotlight(app, &window);
        // Working anywhere else dismisses it, like any other launcher.
        let spotlight = window.clone();
        window.on_window_event(move |event| {
            if !matches!(event, WindowEvent::Focused(false)) {
                return;
            }
            // Pressing the shortcut takes the focus for a moment. Hiding right then would make
            // that same press find the window closed and open it again.
            let spotlight = spotlight.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                if !spotlight.is_focused().unwrap_or(false) {
                    let _ = spotlight.hide();
                }
            });
        });
        show_with_keyboard(&window)?;
    }
    Ok(())
}

/// Shows a window the user just asked for with a global shortcut. GTK did not see that key
/// press, so an X11 window manager takes the window for an uninvited one and withholds the
/// keyboard: nothing can be typed and Escape does nothing. A current timestamp proves intent.
#[cfg(target_os = "linux")]
fn show_with_keyboard(window: &WebviewWindow) -> Result<(), String> {
    use gtk::prelude::{Cast, GtkWindowExt, WidgetExt};

    let target = window.clone();
    window
        .run_on_main_thread(move || {
            let Ok(gtk_window) = target.gtk_window() else {
                return;
            };
            gtk_window.realize();
            let x11 = gtk_window
                .window()
                .and_then(|window| window.downcast::<gdkx11::X11Window>().ok());
            let Some(x11) = x11 else {
                gtk_window.show_all();
                gtk_window.present();
                return;
            };
            let now = gdkx11::functions::x11_get_server_time(&x11);
            x11.set_user_time(now);
            gtk_window.show_all();
            gtk_window.present_with_time(now);
        })
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "linux"))]
fn show_with_keyboard(window: &WebviewWindow) -> Result<(), String> {
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())
}

/// The shortcut closes Spotlight too, so it can be dismissed without keyboard focus.
pub fn toggle_spotlight(app: &AppHandle) -> Result<(), String> {
    match app.get_webview_window("spotlight") {
        Some(window) if window.is_visible().unwrap_or(false) => {
            window.hide().map_err(|error| error.to_string())
        }
        _ => open_desktop_window(app, "spotlight"),
    }
}

/// Centered in the upper part of the screen the pointer is on.
fn position_spotlight(app: &AppHandle, window: &WebviewWindow) {
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|cursor| app.monitor_from_point(cursor.x, cursor.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        return;
    };
    let width = (SPOTLIGHT_WIDTH * monitor.scale_factor()) as i32;
    let (origin, size) = (monitor.position(), monitor.size());
    let _ = window.set_position(PhysicalPosition::new(
        origin.x + (size.width as i32 - width) / 2,
        origin.y + size.height as i32 / 5,
    ));
}

pub fn hide_window(app: &AppHandle, label: &str) -> Result<(), String> {
    app.get_webview_window(label)
        .ok_or_else(|| format!("window '{label}' is not open"))?
        .hide()
        .map_err(|error| error.to_string())
}

pub fn close_window(app: &AppHandle, label: &str) -> Result<(), String> {
    app.get_webview_window(label)
        .ok_or_else(|| format!("window '{label}' is not open"))?
        .close()
        .map_err(|error| error.to_string())
}

pub fn resize_window(app: &AppHandle, label: &str, width: u32, height: u32) -> Result<(), String> {
    app.get_webview_window(label)
        .ok_or_else(|| format!("window '{label}' is not open"))?
        .set_size(LogicalSize::new(width, height))
        .map_err(|error| error.to_string())
}

pub fn position_widget(app: &AppHandle) {
    let Some(widget) = app.get_webview_window("widget") else {
        return;
    };
    let Ok(Some(monitor)) = widget.primary_monitor() else {
        return;
    };
    let size = monitor.size();
    let x = size.width.saturating_sub(190) as i32;
    let _ = widget.set_position(PhysicalPosition::new(x, 40));
}

pub fn emit_to_main(app: &AppHandle, event: &str, payload: impl Serialize + Clone) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.emit(event, payload);
        let _ = main.show();
        let _ = main.set_focus();
    }
}

#[tauri::command]
pub(crate) fn open_window(app: AppHandle, kind: String) -> Result<(), String> {
    if kind == "main" {
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| "main window is unavailable".to_string())?;
        window.show().map_err(|error| error.to_string())?;
        window.set_focus().map_err(|error| error.to_string())?;
        return Ok(());
    }
    open_desktop_window(&app, &kind)?;
    if kind == "widget" {
        position_widget(&app);
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn hide_desktop_window(app: AppHandle, label: String) -> Result<(), String> {
    hide_window(&app, &label)
}

#[tauri::command]
pub(crate) fn close_desktop_window(app: AppHandle, label: String) -> Result<(), String> {
    close_window(&app, &label)?;
    if label == "screen-picker" {
        if let Some(controls) = app.get_webview_window("live-translate-controls") {
            let _ = controls.close();
        }
        reset_live_translate_interaction();
        if let Some(main) = app.get_webview_window("main") {
            main.show().map_err(|error| error.to_string())?;
            main.set_focus().map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn resize_desktop_window(
    app: AppHandle,
    label: String,
    width: u32,
    height: u32,
) -> Result<(), String> {
    resize_window(&app, &label, width, height)
}

#[tauri::command]
pub(crate) fn submit_spotlight(app: AppHandle, query: String) {
    emit_to_main(&app, "spotlight-to-chat", query);
    let _ = hide_window(&app, "spotlight");
}

#[tauri::command]
pub(crate) fn set_ai_state(app: AppHandle, state: String) {
    if let Some(widget) = app.get_webview_window("widget") {
        let _ = widget.emit("widget-state", state);
    }
}
