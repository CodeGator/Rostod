//! The Start-menu entry and the Windows taskbar pin request.
//!
//! Windows will not let an app pin itself silently: a Start entry has to exist,
//! the request has to come from the foreground, and the user confirms it in a
//! system prompt. This module prepares the entry and starts that request.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use eframe::egui::Color32;
use windows::core::{Interface, GUID, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    IShellLinkW, SHStrDupW, SetCurrentProcessExplicitAppUserModelID, ShellLink,
};
use windows::UI::Shell::TaskbarManager;
use windows_future::IAsyncOperation;

/// The identity shared by the window and its Start entry, so Windows treats
/// the running app and the shortcut as the same thing when pinning.
pub const APP_ID: &str = "CodeGator.Rostod";

/// Give this process the same identity as the Start entry. Must run before
/// the window is created.
pub fn set_process_app_id() {
    let app_id = wide(OsStr::new(APP_ID));
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(app_id.as_ptr())) };
}

/// Create or refresh the per-user Start entry that pinning needs. An
/// installed copy leaves this to its installer, which owns an all-users entry
/// with the same AppUserModelID.
pub fn ensure_start_entry(accent: Color32) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Could not find Rostod's own path: {err}"))?;
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Err("APPDATA is not set, so Rostod cannot add a Start entry.".into());
    };
    let appdata = PathBuf::from(appdata);

    let programs = appdata.join(r"Microsoft\Windows\Start Menu\Programs");
    std::fs::create_dir_all(&programs)
        .map_err(|err| format!("Could not open the Start menu folder: {err}"))?;
    let shortcut = programs.join("Rostod.lnk");
    if in_program_files(&exe) {
        // The installer owns the all-users entry. Remove a per-user entry left
        // by an earlier portable run so the two cannot compete.
        let machine = std::env::var_os("PROGRAMDATA").map(|root| {
            PathBuf::from(root).join(r"Microsoft\Windows\Start Menu\Programs\Rostod.lnk")
        });
        if machine.is_some_and(|path| path.is_file()) {
            let _ = std::fs::remove_file(&shortcut);
            return Ok(());
        }
    }

    let icon = appdata.join(r"Rostod\rostod.ico");
    crate::icon::write_ico(&icon, accent)
        .map_err(|err| format!("Could not write Rostod's icon: {err}"))?;

    let exe_w = wide(exe.as_os_str());
    let workdir = exe.parent().unwrap_or(Path::new("."));
    let workdir_w = wide(workdir.as_os_str());
    let shortcut_w = wide(shortcut.as_os_str());
    let icon_w = wide(icon.as_os_str());
    let description_w = wide(OsStr::new("Rostod - a Start menu replacement"));
    let app_id_w = wide(OsStr::new(APP_ID));

    unsafe {
        // The eframe thread may already have COM; either apartment can create
        // a shell link, so only a failure to create the object matters.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|err| format!("Could not create the Start shortcut: {err}"))?;
        link.SetPath(PCWSTR(exe_w.as_ptr()))
            .map_err(|err| format!("Could not point the Start shortcut at Rostod: {err}"))?;
        link.SetWorkingDirectory(PCWSTR(workdir_w.as_ptr()))
            .map_err(|err| format!("Could not set the Start shortcut's folder: {err}"))?;
        link.SetDescription(PCWSTR(description_w.as_ptr()))
            .map_err(|err| format!("Could not describe the Start shortcut: {err}"))?;
        link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0)
            .map_err(|err| format!("Could not give the Start shortcut its icon: {err}"))?;
        let store: IPropertyStore = link
            .cast()
            .map_err(|err| format!("Could not set the Start shortcut's identity: {err}"))?;
        // SHStrDupW allocates the string with CoTaskMemAlloc, so the property
        // store and PropVariantClear can own and release it safely.
        let aumid = SHStrDupW(PCWSTR(app_id_w.as_ptr()))
            .map_err(|err| format!("Could not allocate the Start shortcut's identity: {err}"))?;
        let mut id = PROPVARIANT::default();
        (*id.Anonymous.Anonymous).vt = VT_LPWSTR;
        (*id.Anonymous.Anonymous).Anonymous.pwszVal = aumid;
        let stored = store
            .SetValue(&app_user_model_id(), &id)
            .and_then(|_| store.Commit())
            .map_err(|err| format!("Could not save the Start shortcut's identity: {err}"));
        let saved = stored.and_then(|_| {
            let file: IPersistFile = link
                .cast()
                .map_err(|err| format!("Could not save the Start shortcut: {err}"))?;
            file.Save(PCWSTR(shortcut_w.as_ptr()), true)
                .map_err(|err| format!("Could not save the Start shortcut: {err}"))
        });
        let _ = PropVariantClear(&mut id);
        saved?;
    }

    Ok(())
}

/// Ask Windows to pin this app, showing its confirmation prompt.
///
/// Must be called on the foreground UI thread; the returned operation is
/// polled by the panel while the prompt is up.
pub fn request_pin() -> Result<IAsyncOperation<bool>, String> {
    let manager = TaskbarManager::GetDefault()
        .map_err(|err| format!("This Windows build cannot pin apps: {err}"))?;
    if !manager.IsSupported().unwrap_or(false) {
        return Err("This Windows build does not support taskbar pinning.".into());
    }
    if !manager.IsPinningAllowed().unwrap_or(false) {
        return Err("Windows is not allowing taskbar pins right now.".into());
    }
    manager
        .RequestPinCurrentAppAsync()
        .map_err(|err| format!("Windows refused the pin request: {err}"))
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Whether this is the installed copy under Program Files, rather than a
/// development or portable build that has to make its own Start entry.
fn in_program_files(exe: &Path) -> bool {
    let exe = exe.to_string_lossy().to_lowercase();
    ["PROGRAMFILES", "PROGRAMW6432"]
        .iter()
        .filter_map(std::env::var_os)
        .any(|root| {
            let root = PathBuf::from(root)
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_lowercase();
            !root.is_empty() && exe.starts_with(&format!("{root}\\"))
        })
}

fn app_user_model_id() -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    }
}
