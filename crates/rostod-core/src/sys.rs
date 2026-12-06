//! Absolute paths to the Windows tools Rostod shells out to.
//!
//! `Command::new("explorer.exe")` lets `CreateProcess` find an executable in
//! Rostod's own directory first, so every System32 tool is named in full.

use std::path::PathBuf;

/// `%SystemRoot%\System32\<name>`.
pub fn system32(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(name)
}
