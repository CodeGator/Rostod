//! The notification-area icon, and the message loop that keeps the process alive: left click brings the dock up,
//! right click offers Open and Quit.

use std::sync::atomic::{AtomicU32, Ordering};

use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostQuitMessage, PostThreadMessageW, TranslateMessage, MSG,
    WM_QUIT,
};

/// The thread whose message loop `run` is in, so another thread can end it.
static LOOP_THREAD: AtomicU32 = AtomicU32::new(0);

/// End `run`'s message loop from any thread, so that Rostod can close (to be updated, for instance).
pub fn quit() {
    let thread = LOOP_THREAD.load(Ordering::Acquire);
    if thread != 0 {
        // SAFETY: no pointers are passed; a thread that has gone makes the call fail, which does no harm.
        let _ =
            unsafe { PostThreadMessageW(thread, WM_QUIT, Default::default(), Default::default()) };
    }
}

/// Show the icon and run this thread's message loop until Quit is chosen. `open` runs on a left click or
/// "Open Rostod"; `quit` runs before the loop ends. Without an icon (the system refused one) the loop still runs,
/// since it is what keeps Rostod running.
pub fn run(open: impl Fn() + Send + Sync + 'static, quit: impl Fn() + Send + Sync + 'static) {
    let menu = Menu::new();
    let open_item = MenuItem::new("Open Rostod", true, None);
    let quit_item = MenuItem::new("Quit Rostod", true, None);
    if let Err(why) = menu.append_items(&[&open_item, &quit_item]) {
        crate::log::note("building the tray menu", &why);
    }
    let open_id = open_item.id().0.clone();
    let quit_id = quit_item.id().0.clone();

    let icon = Icon::from_rgba(crate::icon::rgba(), 32, 32)
        .ok()
        .and_then(|icon| {
            TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip("Rostod")
                .with_icon(icon)
                .build()
                .ok()
        });

    let open = std::sync::Arc::new(open);
    let on_click = open.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            (*on_click)();
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if event.id.0 == open_id {
            (*open)();
        } else if event.id.0 == quit_id {
            quit();
            // SAFETY: no arguments; the handler runs from the message loop on this thread, which is the one to stop.
            unsafe { PostQuitMessage(0) };
        }
    })));

    // SAFETY: no arguments; this thread is the one `quit` posts to.
    LOOP_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    // SAFETY: `msg` outlives the calls, and this thread owns the message loop it pumps.
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(icon);
}
