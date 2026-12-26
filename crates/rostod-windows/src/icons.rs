//! Real app icons via the Windows shell image factory, with a disk cache.
//!
//! Extraction costs ~30 ms per app, so every icon is stored as raw RGBA under
//! `%LOCALAPPDATA%\Rostod\icons` and reused until its shortcut changes. The
//! first run is spread over a few worker threads.

use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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
const CACHE_MAGIC: &[u8; 4] = b"RST1";
/// A ceiling for the icon cache, about 24 MB of 64 px RGBA. The sweep keeps
/// the newest files.
const MAX_CACHE_FILES: usize = 1_500;

/// Why an app's icon could not be had from the shell. [`Display`](std::fmt::Display) says which step failed.
#[derive(Debug)]
pub enum IconError {
    /// The shell has no item for the app.
    Item(windows::core::Error),
    /// The item gave no image.
    Image(windows::core::Error),
    /// The image's size could not be read.
    Unreadable,
    /// The image is a size no icon is (width, height).
    BadSize(i32, i32),
    /// None of the image's rows could be read.
    NoRows,
}

impl std::fmt::Display for IconError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IconError::Item(why) => write!(f, "item: {why}"),
            IconError::Image(why) => write!(f, "image: {why}"),
            IconError::Unreadable => write!(f, "GetObjectW failed"),
            IconError::BadSize(w, h) => write!(f, "bad bitmap size {w}x{h}"),
            IconError::NoRows => write!(f, "GetDIBits returned 0 rows"),
        }
    }
}

impl std::error::Error for IconError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            IconError::Item(why) | IconError::Image(why) => Some(why),
            _ => None,
        }
    }
}

/// An icon as read from the shell or the cache: premultiplied RGBA, row by row.
struct Image {
    size: [usize; 2],
    pixels: Vec<[u8; 4]>,
}

impl Image {
    fn from_rgba_premultiplied(size: [usize; 2], rgba: &[u8]) -> Image {
        Image {
            size,
            pixels: rgba.as_chunks::<4>().0.to_vec(),
        }
    }

    fn from_rgba_unmultiplied(size: [usize; 2], rgba: &[u8]) -> Image {
        let premul = |c: u8, a: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
        Image {
            size,
            pixels: rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    [
                        premul(p[0], p[3]),
                        premul(p[1], p[3]),
                        premul(p[2], p[3]),
                        p[3],
                    ]
                })
                .collect(),
        }
    }
}

/// Diagnostic: run one app through the real cache-first path.
/// Returns `(width, height, came_from_cache)`.
pub fn warm(entry: &AppEntry) -> Result<(usize, usize, bool), IconError> {
    // SAFETY: no pointers; starting COM again on a thread that already has it is harmless, and the result is ignored.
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

/// An icon's pixels without a texture: premultiplied RGBA, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// The icon for `entry` from the cache, or from the shell when it is not cached yet. For windows that draw
/// themselves; the calling thread needs COM (apartment-threaded, as the loader's workers have it).
pub fn pixels(entry: &AppEntry) -> Option<Pixels> {
    let image = obtain(entry).ok()?;
    let rgba = image.pixels.iter().flatten().copied().collect();
    Some(Pixels {
        w: image.size[0] as u32,
        h: image.size[1] as u32,
        rgba,
    })
}

/// Cache first, shell second.
fn obtain(entry: &AppEntry) -> Result<Image, IconError> {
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
    // SAFETY: COM is started on this thread, the interfaces are used only here, and `wide` is NUL-terminated and outlives
    // `Load`. `buffer` is the length `GetPath` is told.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

        // Room for a path past the old 260-character limit, which a long one would be cut to.
        let mut buffer = [0u16; 4096];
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
/// shell. The dock calls this when the user asks for fresh icons, which is the
/// way out of a picture the shell handed back from its own stale cache.
pub fn clear() {
    if let Some(dir) = crate::paths::local_dir().map(|dir| dir.join("icons")) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Delete one app's cached icon, so the next load draws it again from the shell.
pub fn forget(key: &str) {
    if let Some(path) = cache_file(key) {
        let _ = std::fs::remove_file(path);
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

fn read_cached(path: &Path, stamp: u64) -> Option<Image> {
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
    let pixels = bytes.as_chunks::<4>().0.to_vec();

    Some(Image {
        size: [width, height],
        pixels,
    })
}

fn write_cached(path: &Path, stamp: u64, image: &Image) {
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
        out.extend_from_slice(pixel);
    }

    // Write through a temporary file so a killed process can't leave a
    // half-written icon behind. It is named for this write alone: two threads
    // asking for the same app's icon at once must not share one.
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let temp = path.with_extension(format!("{}.tmp", WRITES.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&temp, out).is_ok() && std::fs::rename(&temp, path).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

fn extract(parsing_name: &str) -> Result<Image, IconError> {
    // SAFETY: `HSTRING` is NUL-terminated and outlives the call. The bitmap the factory returns is ours alone, read once
    // by `bitmap_to_image` and deleted right after.
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None)
                .map_err(IconError::Item)?;
        let size = SIZE {
            cx: ICON_PX as i32,
            cy: ICON_PX as i32,
        };
        let bitmap = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .map_err(IconError::Image)?;
        let image = bitmap_to_image(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        image
    }
}

unsafe fn bitmap_to_image(bitmap: HBITMAP) -> Result<Image, IconError> {
    let mut header = BITMAP::default();
    if GetObjectW(
        HGDIOBJ(bitmap.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut header as *mut _ as *mut _),
    ) == 0
    {
        return Err(IconError::Unreadable);
    }

    let width = header.bmWidth;
    let height = header.bmHeight;
    if width <= 0 || height <= 0 || width > 1024 || height > 1024 {
        return Err(IconError::BadSize(width, height));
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
        return Err(IconError::NoRows);
    }

    // The DIB is BGRA; the cache keeps RGBA.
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
        Image::from_rgba_unmultiplied(size, &pixels)
    } else {
        Image::from_rgba_premultiplied(size, &pixels)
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

    fn image(w: usize, h: usize) -> Image {
        Image {
            size: [w, h],
            pixels: (0..w * h).map(|n| [n as u8, 1, 2, 255]).collect(),
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rostod-icons-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A cache file as `write_cached` lays it out, with any part of it wrong.
    fn raw_cache(magic: &[u8; 4], stamp: u64, w: u32, h: u32, pixel_bytes: usize) -> Vec<u8> {
        let mut data = magic.to_vec();
        data.extend(stamp.to_le_bytes());
        data.extend(w.to_le_bytes());
        data.extend(h.to_le_bytes());
        data.extend(std::iter::repeat_n(7u8, pixel_bytes));
        data
    }

    #[test]
    fn a_cached_icon_comes_back_as_it_went_in() {
        let dir = scratch("roundtrip");
        let file = dir.join("sub").join("a.rst");
        let icon = image(4, 3);
        write_cached(&file, 42, &icon);
        let back = read_cached(&file, 42).expect("a fresh cache file reads");
        assert_eq!(back.size, [4, 3]);
        assert_eq!(back.pixels, icon.pixels);
        assert!(
            read_cached(&file, 43).is_none(),
            "another stamp is another icon"
        );
        assert!(read_cached(&dir.join("none.rst"), 42).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_cache_file_is_not_believed() {
        let dir = scratch("damaged");
        let file = dir.join("x.rst");
        let good = 2 * 2 * 4;
        let cases: [(&str, Vec<u8>); 9] = [
            ("empty", Vec::new()),
            ("short", b"RST1".to_vec()),
            ("magic", raw_cache(b"NOPE", 1, 2, 2, good)),
            ("no width", raw_cache(CACHE_MAGIC, 1, 0, 2, 0)),
            ("no height", raw_cache(CACHE_MAGIC, 1, 2, 0, 0)),
            ("too wide", raw_cache(CACHE_MAGIC, 1, 513, 1, 513 * 4)),
            ("too tall", raw_cache(CACHE_MAGIC, 1, 1, 513, 513 * 4)),
            ("too few pixels", raw_cache(CACHE_MAGIC, 1, 2, 2, good - 4)),
            ("too many pixels", raw_cache(CACHE_MAGIC, 1, 2, 2, good + 4)),
        ];
        for (what, data) in cases {
            std::fs::write(&file, data).unwrap();
            assert!(read_cached(&file, 1).is_none(), "{what}");
        }
        // and the same layout, right, is accepted
        std::fs::write(&file, raw_cache(CACHE_MAGIC, 1, 2, 2, good)).unwrap();
        assert!(read_cached(&file, 1).is_some());
        // a huge claimed size does not allocate or overflow
        std::fs::write(&file, raw_cache(CACHE_MAGIC, 1, u32::MAX, u32::MAX, 8)).unwrap();
        assert!(read_cached(&file, 1).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cache_name_follows_from_the_key_alone() {
        // FNV-1a's published values for "" and "a": the names on disk must not change between versions
        assert_eq!(cache_hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(cache_hash("a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(cache_hash("apps:A"), cache_hash("apps:B"));
    }

    #[test]
    fn colour_is_scaled_by_alpha_when_an_icon_is_made_premultiplied() {
        let icon =
            Image::from_rgba_unmultiplied([3, 1], &[255, 128, 0, 128, 10, 20, 30, 0, 9, 8, 7, 255]);
        assert_eq!(
            icon.pixels,
            [[128, 64, 0, 128], [0, 0, 0, 0], [9, 8, 7, 255]]
        );
        let same = Image::from_rgba_premultiplied([1, 1], &[1, 2, 3, 4]);
        assert_eq!(same.pixels, [[1, 2, 3, 4]]);
    }

    #[test]
    fn a_cache_over_its_ceiling_loses_its_oldest_icons_first() {
        let total = MAX_CACHE_FILES + 5;
        let names: Vec<PathBuf> = (0..total as u64)
            .map(|n| PathBuf::from(format!("{n:016x}.rst")))
            .collect();
        let keep: HashSet<u64> = (0..total as u64).collect();
        // handed over newest first, to show the order comes from the dates
        let files: Vec<(PathBuf, u64)> = names
            .iter()
            .enumerate()
            .rev()
            .map(|(n, path)| (path.clone(), n as u64))
            .collect();
        assert_eq!(surplus(files, &keep), names[..5]);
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
