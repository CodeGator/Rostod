//! Real app icons via the Windows shell image factory, with a disk cache.
//!
//! Extraction costs ~30 ms per app, so every icon is stored as raw RGBA under
//! `%LOCALAPPDATA%\Rostod\icons` and reused until its shortcut changes. The
//! first run is spread over a few worker threads.

use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    STGM_READ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName, ShellLink,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};

use rostod_core::apps::{AppEntry, Target};

/// Rendered at 64 px so the icon stays sharp when Windows scales the UI.
const ICON_PX: u32 = 64;
/// Parallel extractors for a cold cache; a warm one does not care.
const WORKERS: usize = 4;
const CACHE_MAGIC: &[u8; 4] = b"RST1";
/// A ceiling for the icon cache, about 24 MB of 64 px RGBA. The sweep keeps
/// the newest files.
const MAX_CACHE_FILES: usize = 1_500;

/// Load icons for `entries` and upload each as a texture. Results arrive on
/// `tx` as `(key, texture)`, cache hits first since they need no shell work.
pub fn spawn_loader(
    ctx: egui::Context,
    entries: Vec<AppEntry>,
    tx: Sender<(String, TextureHandle)>,
) {
    if entries.is_empty() {
        return;
    }

    // Extracting costs ~56 ms per icon and happens in the shell's process, so a
    // cold cache is worth sharing between workers. A warm one finishes in a few
    // milliseconds either way.
    let per_worker = entries.len().div_ceil(WORKERS);
    let mut rest = entries;
    while !rest.is_empty() {
        let take = per_worker.min(rest.len());
        let tail = rest.split_off(take);
        let chunk = rest;
        rest = tail;

        let ctx = ctx.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            // Safe: each worker only touches COM through its own apartment.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            for entry in chunk {
                match obtain(&entry) {
                    Ok(image) => {
                        let texture = ctx.load_texture(
                            format!("icon:{}", entry.key),
                            image,
                            TextureOptions::LINEAR,
                        );
                        if tx.send((entry.key, texture)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                    Err(reason) => {
                        if std::env::var_os("ROSTOD_DEBUG_ICONS").is_some() {
                            eprintln!("icon failed for {}: {reason}", entry.parsing_name());
                        }
                    }
                }
            }
        });
    }
}

/// Diagnostic: run one app through the real cache-first path.
/// Returns `(width, height, came_from_cache)`.
pub fn warm(entry: &AppEntry) -> Result<(usize, usize, bool), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let stamp = icon_stamp(entry);
    let path = cache_file(&entry.key);

    if let Some(path) = path.as_ref() {
        if let Some(image) = read_cached(path, stamp) {
            return Ok((image.size[0], image.size[1], true));
        }
    }

    let image = extract(&entry.parsing_name())?;
    if let Some(path) = path.as_ref() {
        write_cached(path, stamp, &image);
    }
    Ok((image.size[0], image.size[1], false))
}

/// Cache first, shell second.
fn obtain(entry: &AppEntry) -> Result<ColorImage, String> {
    let stamp = icon_stamp(entry);
    let path = cache_file(&entry.key);

    if let Some(path) = path.as_ref() {
        if let Some(image) = read_cached(path, stamp) {
            return Ok(image);
        }
    }

    let image = extract(&entry.parsing_name())?;
    if let Some(path) = path.as_ref() {
        write_cached(path, stamp, &image);
    }
    Ok(image)
}

/// What a cached icon is valid for: the shortcut's own timestamp, plus the
/// file it points at. A reinstall or an app update can leave the `.lnk`
/// untouched while changing the icon it resolves to, and a cache that only
/// watched the shortcut would serve the old picture for good.
fn icon_stamp(entry: &AppEntry) -> u64 {
    let stamp = entry.stamp();
    let Target::Shortcut(path) = &entry.target else {
        return stamp;
    };
    let Some(target) = shortcut_target(path) else {
        return stamp;
    };
    let modified = std::fs::metadata(&target)
        .and_then(|data| data.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |age| age.as_secs());
    stamp.wrapping_mul(0x0000_0100_0000_01b3).rotate_left(17)
        ^ modified
        ^ cache_hash(&target.to_string_lossy())
}

/// The file a `.lnk` points at, or `None` when it cannot be read: a `.url`
/// shortcut, a target that has been uninstalled since, or a shell refusal.
fn shortcut_target(path: &Path) -> Option<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

        let mut buffer = [0u16; 260];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let length = buffer.iter().position(|&unit| unit == 0)?;
        if length == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buffer[..length])))
    }
}

/// The name a cached icon gets, derived from the app key.
fn cache_hash(key: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn cache_file(key: &str) -> Option<PathBuf> {
    let dir = crate::paths::local_dir()?.join("icons");
    Some(dir.join(format!("{:016x}.rst", cache_hash(key))))
}

/// Throw every cached icon away, so the next load redraws each one from the
/// shell. The panel calls this when the user asks it to rescan, which is the
/// way out of a picture the shell handed back from its own stale cache.
pub fn clear() {
    if let Some(dir) = crate::paths::local_dir().map(|dir| dir.join("icons")) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Drop cached icons no listed app can use any more, then the oldest ones past
/// the ceiling. Call it once the app list is complete, or store apps would look
/// like orphans.
pub fn prune(entries: &[AppEntry]) {
    let keep = entries
        .iter()
        .map(|entry| cache_hash(&entry.key))
        .collect::<HashSet<_>>();
    prune_cache(&keep);
}

fn prune_cache(keep: &HashSet<u64>) {
    let Some(dir) = crate::paths::local_dir().map(|dir| dir.join("icons")) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };

    let files = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| {
            let path = entry.path();
            let modified = entry
                .metadata()
                .and_then(|data| data.modified())
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |age| age.as_secs());
            (path, modified)
        })
        .collect();

    for path in surplus(files, keep) {
        let _ = std::fs::remove_file(path);
    }
}

/// Which cache files to remove: those naming no listed app, half-written temp
/// files, then the oldest icons once the cache is over its ceiling.
fn surplus(mut files: Vec<(PathBuf, u64)>, keep: &HashSet<u64>) -> Vec<PathBuf> {
    files.sort_by_key(|(_, modified)| *modified);

    let mut used = Vec::new();
    let mut doomed = Vec::new();
    for (path, modified) in files {
        let hash = path
            .extension()
            .filter(|ext| ext.eq_ignore_ascii_case("rst"))
            .and_then(|_| path.file_stem())
            .and_then(|stem| stem.to_str())
            .and_then(|stem| u64::from_str_radix(stem, 16).ok());
        match hash {
            Some(hash) if keep.contains(&hash) => used.push((path, modified)),
            _ => doomed.push(path),
        }
    }

    // `used` is in age order, so the oldest go first.
    let excess = used.len().saturating_sub(MAX_CACHE_FILES);
    doomed.extend(used.into_iter().take(excess).map(|(path, _)| path));
    doomed
}

fn read_cached(path: &Path, stamp: u64) -> Option<ColorImage> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 20 || &data[0..4] != CACHE_MAGIC {
        return None;
    }
    if u64::from_le_bytes(data[4..12].try_into().ok()?) != stamp {
        return None;
    }
    let width = u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;
    let height = u32::from_le_bytes(data[16..20].try_into().ok()?) as usize;
    if width == 0 || height == 0 || width > 512 || height > 512 {
        return None;
    }

    let bytes = &data[20..];
    let expected = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))?;
    if bytes.len() != expected {
        return None;
    }
    let (pixels, _) = bytes.as_chunks::<4>();
    let pixels = pixels
        .iter()
        .map(|pixel| Color32::from_rgba_premultiplied(pixel[0], pixel[1], pixel[2], pixel[3]))
        .collect();

    Some(ColorImage {
        size: [width, height],
        pixels,
    })
}

fn write_cached(path: &Path, stamp: u64, image: &ColorImage) {
    let Some(dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }

    let mut out = Vec::with_capacity(20 + image.pixels.len() * 4);
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&stamp.to_le_bytes());
    out.extend_from_slice(&(image.size[0] as u32).to_le_bytes());
    out.extend_from_slice(&(image.size[1] as u32).to_le_bytes());
    for pixel in &image.pixels {
        out.extend_from_slice(&[pixel.r(), pixel.g(), pixel.b(), pixel.a()]);
    }

    // Write through a temporary file so a killed process can't leave a
    // half-written icon behind.
    let temp = path.with_extension("tmp");
    if std::fs::write(&temp, out).is_ok() {
        let _ = std::fs::rename(&temp, path);
    }
}

fn extract(parsing_name: &str) -> Result<ColorImage, String> {
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None)
                .map_err(|e| format!("item: {e}"))?;
        let size = SIZE {
            cx: ICON_PX as i32,
            cy: ICON_PX as i32,
        };
        let bitmap = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .map_err(|e| format!("image: {e}"))?;
        let image = bitmap_to_image(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        image
    }
}

unsafe fn bitmap_to_image(bitmap: HBITMAP) -> Result<ColorImage, String> {
    let mut header = BITMAP::default();
    if GetObjectW(
        HGDIOBJ(bitmap.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut header as *mut _ as *mut _),
    ) == 0
    {
        return Err("GetObjectW failed".to_string());
    }

    let width = header.bmWidth;
    let height = header.bmHeight;
    if width <= 0 || height <= 0 || width > 1024 || height > 1024 {
        return Err(format!("bad bitmap size {width}x{height}"));
    }

    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0, // BI_RGB
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    let dc = GetDC(None);
    let rows = GetDIBits(
        dc,
        bitmap,
        0,
        height as u32,
        Some(pixels.as_mut_ptr() as *mut _),
        &mut info,
        DIB_RGB_COLORS,
    );
    ReleaseDC(None, dc);
    if rows == 0 {
        return Err("GetDIBits returned 0 rows".to_string());
    }

    // The DIB is BGRA; egui wants RGBA.
    let (quads, _) = pixels.as_chunks_mut::<4>();
    for pixel in quads.iter_mut() {
        pixel.swap(0, 2);
    }

    // Some shell bitmaps come back without an alpha channel.
    if !quads.iter().any(|pixel| pixel[3] != 0) {
        for pixel in quads.iter_mut() {
            pixel[3] = 255;
        }
    }

    // Premultiplied pixels never exceed their alpha; straight ones can.
    let straight = quads.iter().any(|pixel| {
        pixel[3] > 0 && pixel[3] < 255 && pixel[0].max(pixel[1]).max(pixel[2]) > pixel[3]
    });

    let size = [width as usize, height as usize];
    Ok(if straight {
        ColorImage::from_rgba_unmultiplied(size, &pixels)
    } else {
        ColorImage::from_rgba_premultiplied(size, &pixels)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_app_is_stamped_by_its_own_key_alone() {
        let entry = AppEntry {
            name: "Calculator".to_string(),
            name_lower: "calculator".to_string(),
            key: "apps:Calc!App".to_string(),
            folder: None,
            target: Target::Aumid("Calc!App".to_string()),
        };

        assert_eq!(icon_stamp(&entry), entry.stamp());
    }

    #[test]
    fn a_sweep_keeps_the_icons_of_listed_apps() {
        let keep: HashSet<u64> = [cache_hash("apps:Calc")].into_iter().collect();
        let used = PathBuf::from(format!("{:016x}.rst", cache_hash("apps:Calc")));
        let orphan = PathBuf::from(format!("{:016x}.rst", cache_hash(r"C:\Gone.lnk")));
        let half_written = used.with_extension("tmp");

        let doomed = surplus(
            vec![(used, 10), (orphan.clone(), 20), (half_written.clone(), 30)],
            &keep,
        );
        assert_eq!(doomed, vec![orphan, half_written]);
    }

    #[test]
    fn the_oldest_icons_go_once_the_cache_is_full() {
        let total = MAX_CACHE_FILES + 2;
        let files = (0..total)
            .map(|age| (PathBuf::from(format!("{age:016x}.rst")), age as u64))
            .collect();
        let keep: HashSet<u64> = (0..total as u64).collect();

        let doomed = surplus(files, &keep);
        assert_eq!(
            doomed,
            vec![
                PathBuf::from("0000000000000000.rst"),
                PathBuf::from("0000000000000001.rst")
            ]
        );
    }
}
