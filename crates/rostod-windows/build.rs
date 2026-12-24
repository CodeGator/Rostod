//! Builds the list of open-source components Rostod is made from, for the About
//! window's Open Source tab. It is read from the workspace's Cargo.lock and each
//! component's own package (name, version, description, website, license and
//! license files), so it keeps itself up to date. Stored as plain Rust in
//! OUT_DIR/components.rs, so the build needs no dependencies of its own.

// A build script that cannot go on should stop the build, so it may panic.
#![allow(clippy::expect_used)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    components();
}

/// Where Cargo keeps the components' packages.
fn registry_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| PathBuf::from(h).join(".cargo"))
        });
    let Some(home) = home else {
        return Vec::new();
    };
    std::fs::read_dir(home.join("registry").join("src"))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

/// (name, version) of every component from a registry, as listed in Cargo.lock.
fn locked_packages(lock: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            block.lines().find_map(|line| {
                line.trim()
                    .strip_prefix(&format!("{key} = "))
                    .map(|value| value.trim().trim_matches('"').to_string())
            })
        };
        if let (Some(name), Some(version), Some(source)) =
            (field("name"), field("version"), field("source"))
        {
            if source.starts_with("registry+") {
                out.push((name, version));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// A few fields of a component's Cargo.toml [package] section.
#[derive(Default)]
struct Manifest {
    description: String,
    license: String,
    link: String,
    authors: Vec<String>,
}

/// A quoted value, without its quotes; anything else as written.
fn quoted(value: &str) -> String {
    match value.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or("").to_string(),
        None => value.trim_matches('\'').to_string(),
    }
}

fn read_manifest(dir: &Path) -> Manifest {
    let text = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
    let mut manifest = Manifest::default();
    let mut homepage = String::new();
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "description" => {
                manifest.description = quoted(value.trim())
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            "license" => manifest.license = quoted(value.trim()),
            "repository" => manifest.link = quoted(value.trim()),
            "homepage" => homepage = quoted(value.trim()),
            "authors" => {
                manifest.authors = value
                    .trim()
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|author| {
                        author
                            .trim()
                            .trim_matches('"')
                            .split('<')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string()
                    })
                    .filter(|author| !author.is_empty())
                    .collect();
            }
            _ => {}
        }
    }
    if manifest.link.is_empty() {
        manifest.link = homepage;
    }
    manifest
}

/// The license files a component came with (LICENSE, LICENSE-MIT, COPYING ...).
fn license_files(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.path().is_file())
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let upper = name.to_ascii_uppercase();
                    let wanted = ["LICENSE", "LICENCE", "COPYING", "UNLICENSE", "COPYRIGHT"]
                        .iter()
                        .any(|prefix| upper.starts_with(prefix));
                    if !wanted || entry.metadata().map(|m| m.len() > 200_000).unwrap_or(true) {
                        return None;
                    }
                    let text = String::from_utf8_lossy(&std::fs::read(entry.path()).ok()?)
                        .replace("\r\n", "\n");
                    Some((name, text))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

const MIT: &str = "MIT License

Copyright (c) {holders}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the \"Software\"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
";

/// The license text to show for one component: its own files, or else the
/// standard text of the license its package names.
fn license_text(
    name: &str,
    manifest: &Manifest,
    files: &[(String, String)],
    apache: Option<&str>,
) -> String {
    if !files.is_empty() {
        return files
            .iter()
            .map(|(file, text)| {
                if files.len() > 1 {
                    format!(
                        "\u{2500}\u{2500} {file} \u{2500}\u{2500}\n\n{}",
                        text.trim_end()
                    )
                } else {
                    text.trim_end().to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n\n");
    }

    let holders = if manifest.authors.is_empty() {
        format!("the {name} developers")
    } else {
        manifest.authors.join(", ")
    };
    let mut parts = Vec::new();
    if manifest.license.contains("MIT") {
        parts.push(MIT.replace("{holders}", &holders));
    }
    if manifest.license.contains("Apache-2.0") {
        if let Some(apache) = apache {
            parts.push(apache.to_string());
        }
    }
    if parts.is_empty() {
        // No files and no standard text: say where the license is published.
        let id = manifest
            .license
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '(' || c == ')')
            .to_string();
        let stated = if manifest.license.is_empty() {
            "(not stated)"
        } else {
            manifest.license.as_str()
        };
        parts.push(format!(
            "This component is licensed under: {stated}.\n\nIts package came without a license \
             file. The full text of this license is published at \
             https://spdx.org/licenses/{id}.html"
        ));
    }
    parts.join("\n\n\n")
}

fn components() {
    let lock = std::fs::read_to_string("../../Cargo.lock").unwrap_or_default();
    let dirs = registry_dirs();
    let mut found = Vec::new();
    for (name, version) in locked_packages(&lock) {
        let dir = dirs
            .iter()
            .map(|dir| dir.join(format!("{name}-{version}")))
            .find(|dir| dir.is_dir());
        let (manifest, files) = match &dir {
            Some(dir) => (read_manifest(dir), license_files(dir)),
            None => (Manifest::default(), Vec::new()),
        };
        found.push((name, version, manifest, files));
    }

    // The standard Apache 2.0 text, taken from any component that ships it,
    // for the components whose package left its license file out.
    let apache = found
        .iter()
        .flat_map(|(_, _, _, files)| files.iter())
        .find(|(file, text)| {
            file.to_ascii_uppercase().contains("APACHE") && text.contains("Apache License")
        })
        .map(|(_, text)| text.clone());

    let mut texts: Vec<String> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut listed: Vec<(String, String, Manifest, usize)> = Vec::new();
    for (name, version, manifest, files) in found {
        let text = license_text(&name, &manifest, &files, apache.as_deref());
        let index = match seen.get(&text) {
            Some(&index) => index,
            None => {
                texts.push(text.clone());
                seen.insert(text, texts.len() - 1);
                texts.len() - 1
            }
        };
        listed.push((name, version, manifest, index));
    }

    let mut source = String::from("// Generated by build.rs from Cargo.lock. Do not edit.\n\n");
    source.push_str("pub(crate) struct Component {\n");
    source.push_str("    pub(crate) name: &'static str,\n");
    source.push_str("    pub(crate) version: &'static str,\n");
    source.push_str("    pub(crate) description: &'static str,\n");
    source.push_str("    pub(crate) license: &'static str,\n");
    source.push_str("    pub(crate) link: &'static str,\n");
    source.push_str("    pub(crate) text: usize,\n");
    source.push_str("}\n\n");

    source.push_str("pub(crate) static TEXTS: &[&str] = &[\n");
    for text in &texts {
        let _ = writeln!(source, "    {text:?},");
    }
    source.push_str("];\n\n");

    source.push_str("pub(crate) static COMPONENTS: &[Component] = &[\n");
    for (name, version, manifest, text) in &listed {
        let _ = writeln!(
            source,
            "    Component {{ name: {name:?}, version: {version:?}, description: {:?}, \
             license: {:?}, link: {:?}, text: {text} }},",
            manifest.description, manifest.license, manifest.link
        );
    }
    source.push_str("];\n");

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("components.rs");
    std::fs::write(out, source).expect("write components.rs");
}
