//! Absolute paths to the Windows tools Rostod shells out to.
//!
//! `Command::new("explorer.exe")` lets `CreateProcess` find an executable in
//! Rostod's own directory first, so every System32 tool is named in full.

use std::path::PathBuf;

/// `%SystemRoot%\System32\<name>`.
pub fn system32(name: &str) -> PathBuf {
    root().join("System32").join(name)
}

/// `%SystemRoot%\<name>`: the few tools, `explorer.exe` among them, that live in the Windows folder itself rather
/// than in `System32`.
pub fn windows(name: &str) -> PathBuf {
    root().join(name)
}

/// Windows PowerShell 5.1, which is not in System32 itself but one level down.
pub fn powershell() -> PathBuf {
    root()
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

fn root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path built here that points at nothing is a feature that silently never works, so every tool Rostod
    /// names is looked for where it is built.
    #[test]
    fn every_tool_rostod_starts_is_where_the_path_says() {
        for tool in [system32("cmd.exe"), windows("explorer.exe"), powershell()] {
            assert!(tool.is_file(), "{} is missing", tool.display());
        }
        assert!(
            !system32("explorer.exe").exists(),
            "explorer.exe is not in System32"
        );
    }
}
