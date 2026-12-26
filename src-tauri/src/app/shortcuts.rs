use crate::native::windows::toggle_spotlight;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

pub(crate) fn install_shortcuts(app: &AppHandle) -> tauri::Result<()> {
    let main_shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
    let spotlight_shortcut = Shortcut::new(Some(Modifiers::ALT), Code::Space);
    let main_handler = main_shortcut;
    let spotlight_handler = spotlight_shortcut;
    app.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(move |app, shortcut, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }
                if shortcut == &main_handler {
                    if let Some(window) = app.get_webview_window("main") {
                        if window.is_visible().unwrap_or(false) {
                            let _ = window.hide();
                        } else {
                            let _ = window.show();
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                        }
                    }
                } else if shortcut == &spotlight_handler {
                    let _ = toggle_spotlight(app);
                }
            })
            .build(),
    )?;
    let _ = app.global_shortcut().register(main_shortcut);
    let _ = app.global_shortcut().register(spotlight_shortcut);
    Ok(())
}
