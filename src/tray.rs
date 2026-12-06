//! System tray icon: left click summons Rostod, right click offers Open/Quit.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{Color32, Context, ViewportCommand};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

use crate::single;

pub struct Tray {
    /// Dropping the icon removes it from the notification area.
    _icon: TrayIcon,
}

pub fn install(
    ctx: Context,
    show_requested: Arc<AtomicBool>,
    accent: Color32,
) -> Option<Tray> {
    let menu = Menu::new();
    let open = MenuItem::new("Open Rostod", true, None);
    let quit = MenuItem::new("Quit Rostod", true, None);
    menu.append_items(&[&open, &quit]).ok()?;

    let icon = Icon::from_rgba(icon_rgba(accent), 32, 32).ok()?;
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
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        ctx.request_repaint();
                    }
                }
                Err(_) => continue,
            }
        });
    }

    Some(Tray { _icon: tray })
}

/// A 32 px accent tile with four white squares, echoing the app grid.
fn icon_rgba(accent: Color32) -> Vec<u8> {
    const SIZE: usize = 32;
    const RADIUS: f32 = 7.0;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let cx = fx.clamp(RADIUS, SIZE as f32 - RADIUS);
            let cy = fy.clamp(RADIUS, SIZE as f32 - RADIUS);
            let distance = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            if distance <= RADIUS {
                let at = (y * SIZE + x) * 4;
                rgba[at] = accent.r();
                rgba[at + 1] = accent.g();
                rgba[at + 2] = accent.b();
                rgba[at + 3] = 255;
            }
        }
    }

    for (ox, oy) in [(9usize, 9usize), (19, 9), (9, 19), (19, 19)] {
        for y in oy..oy + 4 {
            for x in ox..ox + 4 {
                let at = (y * SIZE + x) * 4;
                rgba[at] = 255;
                rgba[at + 1] = 255;
                rgba[at + 2] = 255;
                rgba[at + 3] = 255;
            }
        }
    }

    rgba
}
