//! Extension discovery and import status.
//!
//! The settings UI consumes this module instead of parsing package directories
//! itself. A broken package becomes one failed entry, never a failed app start.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::config;
use crate::model::{Built, Extension};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionState {
    Enabled,
    Disabled,
    Failed,
}

#[derive(Debug, Clone)]
pub struct ExtensionEntry {
    pub path: PathBuf,
    pub name: String,
    pub identifier: Option<String>,
    pub state: ExtensionState,
    pub action_count: usize,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub extension: Option<Extension>,
}

impl ExtensionEntry {
    pub fn is_enabled(&self) -> bool {
        self.state == ExtensionState::Enabled
    }

    pub fn disable(&mut self) {
        if self.state == ExtensionState::Enabled {
            self.state = ExtensionState::Disabled;
        }
    }

    pub fn enable(&mut self) {
        if self.state == ExtensionState::Disabled {
            self.state = ExtensionState::Enabled;
        }
    }
}

/// Scan one directory for extension packages.
///
/// A package is a directory, matching PopClip's bundle layout. `*.mioclipextz`
/// and `*.popclipextz` archives found in the directory are unpacked in place
/// first — dropping the zip into the folder *is* the install. Files and
/// unrelated directories are ignored. Results are sorted by display name so
/// the UI does not jump around between scans.
pub fn scan_directory(root: &Path) -> std::io::Result<Vec<ExtensionEntry>> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }

    unpack_archives(root);

    let mut entries = Vec::new();
    for item in std::fs::read_dir(root)? {
        let path = item?.path();
        if !path.is_dir()
            || !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".mioclipext") || name.ends_with(".popclipext"))
        {
            continue;
        }
        entries.push(load_entry(path));
    }

    entries.sort_by_cached_key(|entry| entry.name.to_ascii_lowercase());
    Ok(entries)
}

/// Unpack every `*.extz` archive in `root` into a sibling package directory.
///
/// Re-extraction is skipped when the directory already exists: the zip is the
/// installer, not a synchronised mirror, and re-installing means deleting the
/// folder. A bad archive is logged and left alone rather than failing the
/// whole scan — one corrupt download must not hide every working extension.
fn unpack_archives(root: &Path) {
    let archives = match std::fs::read_dir(root) {
        Ok(items) => items
            .filter_map(|item| item.ok())
            .map(|item| item.path())
            .filter(|path| {
                path.is_file()
                    && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                        let e_lower = e.to_ascii_lowercase();
                        matches!(e_lower.as_str(), "mioclipextz" | "popclipextz")
                    })
            })
            .collect::<Vec<_>>(),
        Err(_) => return,
    };

    for archive in archives {
        // `foo.mioclipextz` → `foo.mioclipext`: drop the trailing `z` from the
        // file name, not the extension — `with_extension("")` would leave a
        // bare `foo` that the package scan below would never pick up.
        let target = match archive.file_stem().and_then(|s| s.to_str()) {
            Some(stem) => archive.with_file_name(format!("{stem}.mioclipext")),
            None => continue,
        };
        if target.exists() {
            continue;
        }
        if let Err(e) = unpack(&archive, &target) {
            tracing::warn!("could not unpack {}: {e}", archive.display());
            let _ = std::fs::remove_dir_all(&target);
        } else {
            // Once unpacked, remove the installer archive file so it doesn't duplicate storage
            // or re-extract upon user deletion.
            let _ = std::fs::remove_file(&archive);
        }
    }
}

/// How much an archive may unpack to. A package holds a config, icons and a
/// few scripts; anything bigger is a mistake or worse.
const MAX_UNPACKED_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 500;

fn unpack(archive: &Path, target: &Path) -> anyhow::Result<()> {
    let file = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)?;

    let mut names = zip
        .file_names()
        .map(|name| name.map(|s| s.into_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    // If every entry sits under one single top-level directory, that directory
    // is the package — both conventions occur in the wild.
    let strip = common_prefix(&mut names);

    let mut total: u64 = 0;
    if zip.len() > MAX_ENTRIES {
        anyhow::bail!("{} entries exceeds the limit of {MAX_ENTRIES}", zip.len());
    }
    std::fs::create_dir_all(target)?;

    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        // `mangled_name` sanitises to a plain relative path; we re-check the
        // components ourselves anyway, belt and braces against zip-slip.
        let name = entry.name()?.into_owned();
        let relative = match strip.as_deref() {
            Some(prefix) => name.strip_prefix(prefix).unwrap_or(&name),
            None => &name,
        };
        if relative.is_empty() {
            continue;
        }
        // The escape check runs on the *relative* path from the archive, not
        // the joined absolute one — an absolute destination on Windows always
        // carries a `C:\` prefix component and would trip it on every entry.
        // `..` is zip-slip; a root or drive prefix is an absolute path being
        // smuggled in; both are refused.
        let dangerous = Path::new(relative).components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        });
        if dangerous {
            anyhow::bail!("refusing to extract {name:?} outside the package");
        }
        let destination = target.join(relative);

        if entry.is_dir() {
            std::fs::create_dir_all(&destination)?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }

        total = total
            .checked_add(entry.size())
            .context("archive size overflow")?;
        if total > MAX_UNPACKED_BYTES {
            anyhow::bail!("archive unpacks past {MAX_UNPACKED_BYTES} bytes");
        }

        let mut out = std::fs::File::create(&destination)?;
        let expected = entry.size();
        let copied = std::io::copy(&mut std::io::Read::take(&mut entry, expected + 1), &mut out)?;
        anyhow::ensure!(copied == expected, "incorrect uncompressed size for {name}");
    }
    Ok(())
}

/// The single directory all names share, with a trailing separator — or
/// `None` when entries sit at several top levels (the archive root is then
/// the package root).
fn common_prefix(names: &mut Vec<String>) -> Option<String> {
    names.retain(|name| !name.is_empty());
    let first = names.first()?;
    let slash = first.find(['/', '\\'])?;
    let prefix = first[..=slash].to_string();
    names
        .iter()
        .all(|name| name.starts_with(&prefix))
        .then_some(prefix)
}

/// Load one package into a displayable management entry.
pub fn load_entry(path: PathBuf) -> ExtensionEntry {
    match config::load_package(&path) {
        Ok(loaded) => match Extension::from_value(&loaded.value) {
            Ok(Built {
                extension,
                warnings,
            }) => ExtensionEntry {
                path,
                name: extension.name.clone(),
                identifier: extension.identifier.clone(),
                state: ExtensionState::Enabled,
                action_count: extension
                    .actions
                    .iter()
                    .filter(|a| a.is_supported_on_current_os())
                    .count(),
                warnings: loaded.warnings.into_iter().chain(warnings).collect(),
                error: None,
                extension: Some(extension),
            },
            Err(error) => failed_entry(path, error.to_string()),
        },
        Err(error) => failed_entry(path, error.to_string()),
    }
}

fn failed_entry(path: PathBuf, error: String) -> ExtensionEntry {
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Broken extension")
        .to_string();
    ExtensionEntry {
        path,
        name,
        identifier: None,
        state: ExtensionState::Failed,
        action_count: 0,
        warnings: Vec::new(),
        error: Some(error),
        extension: None,
    }
}

/// Inspect a package file (`.mioclipextz`) or folder (`.mioclipext`) and extract its display name and identifier.
pub fn inspect_package(path: &Path) -> Result<(String, Option<String>), String> {
    if path.is_dir() {
        let entry = load_entry(path.to_path_buf());
        if let Some(err) = entry.error {
            return Err(err);
        }
        return Ok((entry.name, entry.identifier));
    }

    // It's an archive (.mioclipextz / .zip)
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

    // Find Config.yaml or Config.json or Config.plist inside the zip
    let mut config_entry_name = None;
    for name in zip.file_names() {
        let name = name.map_err(|e| e.to_string())?;
        if Path::new(name.as_ref())
            .file_name()
            .and_then(|f| f.to_str())
            .is_some_and(|f| {
                matches!(
                    f.to_ascii_lowercase().as_str(),
                    "config.yaml" | "config.json" | "config.plist"
                )
            })
        {
            config_entry_name = Some(name.into_owned());
            break;
        }
    }

    if let Some(cfg_name) = config_entry_name {
        if cfg_name.to_lowercase().ends_with(".plist") {
            return Err(
                "Config.plist is a legacy macOS format no longer supported by MioClip; please convert to Config.yaml or Config.json"
                    .into(),
            );
        }
        let format = if cfg_name.to_lowercase().ends_with(".json") {
            config::Format::Json
        } else {
            config::Format::Yaml
        };
        if let Ok(entry) = zip.by_name(&cfg_name) {
            use std::io::Read;
            const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
            let mut content = Vec::new();
            if entry
                .take(MAX_CONFIG_BYTES + 1)
                .read_to_end(&mut content)
                .is_ok()
            {
                if content.len() as u64 > MAX_CONFIG_BYTES {
                    return Err("Extension config file exceeds 1 MiB limit".into());
                }
                let text = String::from_utf8_lossy(&content);
                let source = format!("{}/{}", path.display(), cfg_name);
                if let Ok(loaded) = config::parse_str(&text, format, &source)
                    && let Ok(Built { extension, .. }) = Extension::from_value(&loaded.value)
                {
                    return Ok((extension.name, extension.identifier));
                }
            }
        }
    }

    // Fallback: use file stem
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Extension")
        .to_string();
    Ok((stem, None))
}

/// Install a package archive (`.mioclipextz`) or folder (`.mioclipext`) into the target extensions directory.
pub fn install_package(src: &Path, target_extensions_dir: &Path) -> anyhow::Result<String> {
    std::fs::create_dir_all(target_extensions_dir)?;

    let (ext_name, _) = inspect_package(src).unwrap_or_else(|_| {
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Extension")
            .to_string();
        (stem, None)
    });

    let safe_stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&ext_name);

    let target_dir = target_extensions_dir.join(format!("{safe_stem}.mioclipext"));

    if target_dir.exists() {
        std::fs::remove_dir_all(&target_dir).with_context(|| {
            format!(
                "could not remove existing extension directory: {}",
                target_dir.display()
            )
        })?;
    }

    if src.is_dir() {
        copy_dir_recursive(src, &target_dir)?;
    } else {
        unpack(src, &target_dir)?;
    }

    Ok(ext_name)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            anyhow::bail!(
                "symlinks inside extension package are not permitted: {}",
                entry.path().display()
            );
        }
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&child_src, &child_dst)?;
        } else {
            std::fs::copy(&child_src, &child_dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scans_only_extension_directories() {
        let root = tempdir("scan");
        fs::create_dir(root.join("Ignored")).unwrap();
        fs::write(root.join("not-an-extension.txt"), "x").unwrap();
        fs::create_dir(root.join("Good.mioclipext")).unwrap();
        fs::write(
            root.join("Good.mioclipext/Config.json"),
            r#"{"name":"Good","url":"https://example.com"}"#,
        )
        .unwrap();

        let entries = scan_directory(&root).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Good");
        assert_eq!(entries[0].action_count, 1);
        assert!(entries[0].is_enabled());
    }

    #[test]
    fn broken_package_is_reported_not_panicked() {
        let root = tempdir("broken");
        let path = root.join("Broken.mioclipext");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("Config.json"), "not json").unwrap();

        let entries = scan_directory(&root).unwrap();
        assert_eq!(entries[0].state, ExtensionState::Failed);
        assert!(entries[0].error.is_some());
    }

    #[test]
    fn disabled_entry_can_be_toggled() {
        let root = tempdir("toggle");
        let path = root.join("Toggle.mioclipext");
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("Config.json"),
            r#"{"name":"Toggle","url":"https://example.com"}"#,
        )
        .unwrap();

        let mut entry = load_entry(path);
        entry.disable();
        assert!(!entry.is_enabled());
        entry.enable();
        assert!(entry.is_enabled());
    }

    #[test]
    fn a_zipped_package_installs_itself_on_scan() {
        let root = tempdir("zip");
        // A zip whose entries sit under one top-level directory, the way both
        // `.popclipextz` and mioclip's own zips are laid out.
        let archive = root.join("Zipped.mioclipextz");
        write_zip(
            &archive,
            &[(
                "Zipped.mioclipext/Config.json",
                br#"{"name":"Zipped","url":"https://x.com"}"#.to_vec(),
            )],
        );

        let entries = scan_directory(&root).unwrap();
        assert!(
            entries.iter().any(|e| e.name == "Zipped"),
            "the zip unpacked and loaded"
        );
        assert!(root.join("Zipped.mioclipext/Config.json").is_file());
    }

    #[test]
    fn a_zip_without_a_top_level_directory_also_installs() {
        let root = tempdir("zipflat");
        let archive = root.join("Flat.mioclipextz");
        write_zip(
            &archive,
            &[(
                "Config.json",
                br#"{"name":"Flat","url":"https://x.com"}"#.to_vec(),
            )],
        );

        let entries = scan_directory(&root).unwrap();
        assert!(entries.iter().any(|e| e.name == "Flat"));
    }

    #[test]
    fn an_archive_that_tries_to_escape_is_refused() {
        let root = tempdir("zipslip");
        let archive = root.join("Evil.mioclipextz");
        write_zip(
            &archive,
            &[
                (
                    "Config.json",
                    br#"{"name":"Evil","url":"https://x.com"}"#.to_vec(),
                ),
                ("../escaped.txt", b"gotcha".to_vec()),
            ],
        );

        let entries = scan_directory(&root).unwrap();
        assert!(entries.is_empty(), "nothing loaded from a hostile archive");
        assert!(!root.parent().unwrap().join("escaped.txt").exists());
        // The half-unpacked package is not left behind either.
        assert!(!root.join("Evil.mioclipext").exists());
    }

    #[test]
    fn an_existing_directory_wins_over_its_zip() {
        let root = tempdir("zipdup");
        let archive = root.join("Dup.mioclipextz");
        write_zip(
            &archive,
            &[(
                "Config.json",
                br#"{"name":"Dup","url":"https://x.com"}"#.to_vec(),
            )],
        );
        fs::create_dir_all(root.join("Dup.mioclipext")).unwrap();
        fs::write(
            root.join("Dup.mioclipext/Config.json"),
            r#"{"name":"Customised","url":"https://y.com"}"#,
        )
        .unwrap();

        let entries = scan_directory(&root).unwrap();
        assert!(entries.iter().any(|e| e.name == "Customised"));
    }

    #[test]
    fn test_inspect_and_install_package() {
        let root = tempdir("install_pkg");
        let archive = root.join("MyAwesomeExt.mioclipextz");
        write_zip(
            &archive,
            &[(
                "Config.yaml",
                br#"
name: My Awesome Extension
identifier: com.mioclip.awesome
actions:
  - title: Awesome
    url: https://example.com/***
"#
                .to_vec(),
            )],
        );

        let (name, id) = inspect_package(&archive).unwrap();
        assert_eq!(name, "My Awesome Extension");
        assert_eq!(id.as_deref(), Some("com.mioclip.awesome"));

        let target_ext_dir = root.join("installed_exts");
        let installed_name = install_package(&archive, &target_ext_dir).unwrap();
        assert_eq!(installed_name, "My Awesome Extension");

        let dest_folder = target_ext_dir.join("MyAwesomeExt.mioclipext");
        assert!(dest_folder.is_dir());
        assert!(dest_folder.join("Config.yaml").is_file());

        // Test inspect on folder
        let (folder_name, folder_id) = inspect_package(&dest_folder).unwrap();
        assert_eq!(folder_name, "My Awesome Extension");
        assert_eq!(folder_id.as_deref(), Some("com.mioclip.awesome"));
    }

    /// Minimal zip writer for the fixtures: stored (uncompressed) entries are
    /// enough to exercise the extraction path.
    fn write_zip(path: &std::path::Path, files: &[(&str, Vec<u8>)]) {
        use std::io::Write as _;

        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
        for (name, bytes) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn tempdir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("mioclip_registry_{name}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }
}
