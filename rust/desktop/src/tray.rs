use tauri::{
    App, AppHandle, Manager, Window, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{TrayIconBuilder, TrayIconEvent},
};

const ID: &str = "bridge-main";

struct TrayLabels {
    restore: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

fn labels(english: bool) -> (&'static str, &'static str) {
    if english {
        ("Show Console", "Quit Bridge")
    } else {
        ("显示控制台", "退出应用")
    }
}

pub fn relabel(app: &AppHandle, english: bool) -> tauri::Result<()> {
    let items = app.state::<TrayLabels>();
    let (restore, quit) = labels(english);
    items.restore.set_text(restore)?;
    items.quit.set_text(quit)
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn window_event(window: &Window, event: &WindowEvent) {
    if should_exit_app(
        window.label(),
        matches!(event, WindowEvent::CloseRequested { .. }),
    ) {
        window.app_handle().exit(0);
    }
}

fn should_exit_app(window_label: &str, close_requested: bool) -> bool {
    window_label == "main" && close_requested
}

pub fn install(app: &App, english: bool) -> tauri::Result<()> {
    let (show_text, quit_text) = labels(english);
    let restore = MenuItem::with_id(app, "bridge-show", show_text, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "bridge-quit", quit_text, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&restore, &quit])?;
    app.on_menu_event(|app, event| match event.id().as_ref() {
        "bridge-show" => show(app),
        "bridge-quit" => app.exit(0),
        _ => {}
    });
    #[cfg(target_os = "linux")]
    {
        let file = tauri::menu::Submenu::with_items(app, "Bridge", true, &[&quit])?;
        app.set_menu(Menu::with_items(app, &[&file])?)?;
    }
    app.manage(TrayLabels { restore, quit });
    let tray = TrayIconBuilder::with_id(ID).menu(&menu).tooltip("Bridge");
    #[cfg(target_os = "macos")]
    let tray = tray.icon_templated(tauri::image::Image::from_bytes(include_bytes!(
        "../../../desktop/assets/trayTemplate@2x.png"
    ))?);
    #[cfg(not(target_os = "macos"))]
    let tray = tray.icon(tauri::image::Image::from_bytes(include_bytes!(
        "../../../desktop/assets/icon.png"
    ))?);
    let tray = tray.on_tray_icon_event(|tray, event| {
        if let TrayIconEvent::DoubleClick {
            button: tauri::tray::MouseButton::Left,
            ..
        } = event
        {
            show(tray.app_handle());
        }
    });
    #[cfg(target_os = "linux")]
    if let Err(error) = tray.build(app) {
        eprintln!("系统托盘不可用：{error}");
    }
    #[cfg(not(target_os = "linux"))]
    tray.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_main_window_exits_the_app_but_other_events_do_not() {
        assert!(should_exit_app("main", true));
        assert!(!should_exit_app("main", false));
        assert!(!should_exit_app("secondary", true));
    }
}
