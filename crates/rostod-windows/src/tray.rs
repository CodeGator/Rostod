//! System tray icon: left click summons Rostod, right click offers Open/Quit.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{Context, ViewportCommand};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::single;

pub struct Tray {
    /// Dropping the icon removes it from the notification area.
    _icon: TrayIcon,
}

pub fn install(ctx: Context, show_requested: Arc<AtomicBool>) -> Option<Tray> {
    let menu = Menu::new();
    let open = MenuItem::new("Open Rostod", true, None);
    let quit = MenuItem::new("Quit Rostod", true, None);
    menu.append_items(&[&open, &quit]).ok()?;

    let icon = Icon::from_rgba(crate::icon::rgba(), 32, 32).ok()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Rostod")
        .with_icon(icon)
        .build()
        .ok()?;

    let open_id = open.id().0.clone();
    let quit_id = quit.id().0.clone();

    // Left click on the icon brings the menu back.
    {
        let ctx = ctx.clone();
        let show_requested = show_requested.clone();
        std::thread::spawn(move || loop {
            match TrayIconEvent::receiver().recv_timeout(Duration::from_millis(500)) {
                Ok(TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }) => {
                    show_requested.store(true, Ordering::Relaxed);
                    single::raise_primary_window();
                    ctx.request_repaint();
                }
                Ok(_) => {}
                Err(_) => continue,
            }
        });
    }

    // Context menu items.
    {
        let ctx = ctx.clone();
        let show_requested = show_requested.clone();
        std::thread::spawn(move || loop {
            match MenuEvent::receiver().recv_timeout(Duration::from_millis(500)) {
                Ok(event) => {
                    if event.id.0 == open_id {
                        show_requested.store(true, Ordering::Relaxed);
                        single::raise_primary_window();
                        ctx.request_repaint();
                    } else if event.id.0 == quit_id {
                        // The window is usually hidden, and a hidden window runs no
                        // frames to act on a queued close. Queue it first, then show
                        // the window so the frame loop resumes and honours it.
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        ctx.request_repaint();
                        single::raise_primary_window();
                    }
                }
                Err(_) => continue,
            }
        });
    }

    Some(Tray { _icon: tray })
}
