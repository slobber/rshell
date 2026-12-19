use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, Utc};

use crate::domain::{FileEntry, TransferConflict};

pub fn home_dir() -> PathBuf {
    crate::config::home_dir()
}

pub fn navigation_roots() -> Vec<(String, String)> {
    let mut roots = vec![("Home".to_owned(), display_path(&home_dir()))];
    #[cfg(windows)]
    {
        let drives = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
        for index in 0..26 {
            if drives & (1 << index) == 0 {
                continue;
            }
            let drive = (b'A' + index as u8) as char;
            let path = format!(r"{drive}:\");
            roots.push((path.clone(), path));
        }
    }
    #[cfg(not(windows))]
    roots.push(("/".to_owned(), "/".to_owned()));
    roots
}

pub fn normalize_local_path(path: &str) -> String {
    #[cfg(windows)]
    {
        normalize_windows_path(path)
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

pub fn resolve(path: &str) -> PathBuf {
    if path == "~" || path.is_empty() {
        home_dir()
    } else if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        home_dir().join(rest)
    } else {
        PathBuf::from(normalize_local_path(path))
    }
}

pub fn list(path: &str) -> Result<(String, Vec<FileEntry>), String> {
    let resolved = resolve(path);
    let canonical = fs::canonicalize(&resolved).unwrap_or(resolved);
    let mut entries = Vec::new();

    let read_dir = fs::read_dir(&canonical)
        .map_err(|error| format!("Could not read {}: {error}", canonical.display()))?;
    for item in read_dir {
        let item = item.map_err(|error| error.to_string())?;
        let metadata = match item.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        let is_dir = metadata.is_dir();
        let name = item.file_name().to_string_lossy().into_owned();
        let size = if is_dir { 0 } else { metadata.len() };
        let modified = metadata
            .modified()
            .ok()
            .and_then(format_time)
            .unwrap_or_else(|| "--".to_owned());
        let readonly = metadata.permissions().readonly();
        let perm = format!(
            "{}{}",
            if is_dir { "d" } else { "-" },
            if readonly { "r-xr-xr-x" } else { "rwxrwxrwx" }
        );
        entries.push(FileEntry {
            archive: is_archive(&name),
            name,
            is_dir,
            size,
            modified,
            perm,
            owner: local_owner(),
            symlink: item
                .file_type()
                .map(|kind| kind.is_symlink())
                .unwrap_or(false),
        });
    }

    entries.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok((display_path(&canonical), entries))
}

pub fn join(parent: &str, name: &str) -> String {
    let path = resolve(parent).join(name);
    display_path(&path)
}

pub fn parent(path: &str) -> String {
    let resolved = resolve(path);
    resolved
        .parent()
        .map(display_path)
        .unwrap_or_else(|| display_path(&resolved))
}

pub fn copy_paths_to_directory(
    paths: &[PathBuf],
    destination_dir: &Path,
    conflict: TransferConflict,
) -> Result<(usize, usize), String> {
    let destination_dir = fs::canonicalize(destination_dir).unwrap_or_else(|_| {
        if destination_dir.is_absolute() {
            destination_dir.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_default()
                .join(destination_dir)
        }
    });
    if !destination_dir.is_dir() {
        return Err(format!(
            "Could not copy files: {} is not a directory",
            destination_dir.display()
        ));
    }

    let mut copied = 0;
    let mut skipped = 0;
    for source in paths {
        let Some(name) = source.file_name() else {
            continue;
        };
        let source = fs::canonicalize(source).unwrap_or_else(|_| source.to_path_buf());
        let metadata = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if metadata.file_type().is_symlink() || !(metadata.is_file() || metadata.is_dir()) {
            continue;
        }

        let mut target = destination_dir.join(name);
        let same_path = target.exists()
            && fs::canonicalize(&target)
                .ok()
                .is_some_and(|candidate| candidate == source);
        if same_path {
            target = unique_path(&destination_dir, name, metadata.is_dir());
        } else if metadata.is_dir() && target.starts_with(&source) {
            return Err(format!("Could not copy {} into itself", source.display()));
        } else if target.exists() {
            match conflict {
                TransferConflict::Skip => {
                    skipped += 1;
                    continue;
                }
                TransferConflict::Rename => {
                    target = unique_path(&destination_dir, name, metadata.is_dir());
                }
                TransferConflict::Overwrite => {
                    replace_target(&target, metadata.is_dir())?;
                }
            }
        }
        copy_entry(&source, &target, metadata.is_dir())?;
        copied += 1;
    }
    Ok((copied, skipped))
}

fn replace_target(target: &Path, source_is_dir: bool) -> Result<(), String> {
    let target_metadata = fs::symlink_metadata(target)
        .map_err(|error| format!("Could not inspect {}: {error}", target.display()))?;
    let target_is_dir = target_metadata.is_dir() && !target_metadata.file_type().is_symlink();
    if source_is_dir && target_is_dir {
        return Ok(());
    }
    if target_is_dir {
        fs::remove_dir_all(target)
            .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
    } else {
        fs::remove_file(target)
            .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
    }
    Ok(())
}

fn copy_entry(source: &Path, target: &Path, is_dir: bool) -> Result<(), String> {
    if !is_dir {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        fs::copy(source, target).map_err(|error| {
            format!(
                "Could not copy {} to {}: {error}",
                source.display(),
                target.display()
            )
        })?;
        return Ok(());
    }

    fs::create_dir_all(target)
        .map_err(|error| format!("Could not create {}: {error}", target.display()))?;
    let entries = fs::read_dir(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if file_type.is_symlink() {
            continue;
        }
        let child_source = entry.path();
        if file_type.is_dir() {
            let child_target = target.join(entry.file_name());
            if child_target.exists() {
                replace_target(&child_target, true)?;
            }
            copy_entry(&child_source, &child_target, true)?;
        } else if file_type.is_file() {
            let child_target = target.join(entry.file_name());
            if child_target.is_dir() {
                replace_target(&child_target, false)?;
            }
            copy_entry(&child_source, &child_target, false)?;
        }
    }
    Ok(())
}

fn unique_path(directory: &Path, name: &std::ffi::OsStr, is_dir: bool) -> PathBuf {
    let name = name.to_string_lossy();
    let (stem, extension) = if !is_dir {
        match name.rfind('.') {
            Some(position) if position > 0 => (&name[..position], &name[position..]),
            _ => (name.as_ref(), ""),
        }
    } else {
        (name.as_ref(), "")
    };
    for index in 1_u32.. {
        let candidate = directory.join(format!("{stem} ({index}){extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("the u32 rename suffix space is finite")
}

pub fn read_text(path: &str, max_bytes: usize) -> Result<(String, bool), String> {
    let resolved = resolve(path);
    let metadata = fs::metadata(&resolved)
        .map_err(|error| format!("Could not read {}: {error}", resolved.display()))?;
    if metadata.len() > max_bytes as u64 * 8 {
        return Err(format!(
            "File is too large to open in the built-in editor ({} bytes)",
            metadata.len()
        ));
    }
    let bytes = fs::read(&resolved)
        .map_err(|error| format!("Could not read {}: {error}", resolved.display()))?;
    let truncated = bytes.len() > max_bytes;
    let bytes = &bytes[..bytes.len().min(max_bytes)];
    Ok((String::from_utf8_lossy(bytes).into_owned(), truncated))
}

pub fn write_text(path: &str, content: &str) -> Result<(), String> {
    let resolved = resolve(path);
    fs::write(&resolved, content)
        .map_err(|error| format!("Could not write {}: {error}", resolved.display()))
}

pub fn modified_label(time: SystemTime) -> String {
    format_time(time).unwrap_or_else(|| "--".to_owned())
}

fn format_time(time: SystemTime) -> Option<String> {
    let datetime: DateTime<Utc> = time.into();
    Some(
        datetime
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

fn local_owner() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "local".to_owned())
}

fn is_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".zip", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".7z", ".rar"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

pub fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        normalize_local_path(&format!("\\\\{rest}"))
    } else if let Some(rest) = text.strip_prefix("\\\\?\\") {
        normalize_local_path(rest)
    } else {
        normalize_local_path(&text)
    }
}

#[cfg(windows)]
fn normalize_windows_path(path: &str) -> String {
    let mut text = path;
    let mut unc = false;
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        text = rest;
        unc = true;
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        text = rest;
    }
    if text.is_empty() {
        return String::new();
    }

    let replaced = text.replace('/', r"\");
    let (prefix, rooted, rest) = if unc || replaced.starts_with(r"\\") {
        (r"\\".to_owned(), true, replaced.trim_start_matches('\\'))
    } else if replaced.as_bytes().get(1) == Some(&b':')
        && replaced
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
    {
        let prefix = replaced[..2].to_owned();
        let remainder = &replaced[2..];
        let rooted = remainder.starts_with('\\');
        (prefix, rooted, remainder.trim_start_matches('\\'))
    } else if replaced.starts_with('\\') {
        (String::new(), true, replaced.trim_start_matches('\\'))
    } else {
        (String::new(), false, replaced.as_str())
    };

    let mut components: Vec<&str> = Vec::new();
    for component in rest.split('\\') {
        match component {
            "" | "." => {}
            ".." => {
                if components.last().is_some_and(|last| *last != "..") {
                    components.pop();
                } else if !rooted {
                    components.push(component);
                }
            }
            _ => components.push(component),
        }
    }
    let joined = components.join(r"\");
    if prefix == r"\\" {
        format!(r"\\{joined}")
    } else if prefix.len() == 2 && prefix.as_bytes()[1] == b':' {
        if rooted {
            format!("{prefix}\\{joined}")
        } else {
            format!("{prefix}{joined}")
        }
    } else if rooted {
        format!(r"\{joined}")
    } else if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_paths_to_directory, display_path, join, navigation_roots};
    use crate::domain::TransferConflict;
    use std::path::Path;

    #[test]
    fn display_path_strips_windows_verbatim_prefixes() {
        assert_eq!(
            display_path(Path::new(r"\\?\C:\Users\slobber")),
            r"C:\Users\slobber"
        );
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share\folder")),
            r"\\server\share\folder"
        );
        assert_eq!(
            display_path(Path::new(r"C:\Users\slobber")),
            r"C:\Users\slobber"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_collapse_duplicate_separators() {
        assert_eq!(
            super::normalize_local_path(r"D:\\\abc\\\bcd"),
            r"D:\abc\bcd"
        );
        assert_eq!(super::normalize_local_path(r"D:\\\"), r"D:\");
        assert_eq!(join(r"D:\\\abc\\\", "bcd"), r"D:\abc\bcd");
        assert_eq!(join(r"D:\", "abc"), r"D:\abc");
    }

    #[test]
    fn navigation_roots_include_home_before_drives() {
        let roots = navigation_roots();
        assert_eq!(roots[0].0, "Home");
        #[cfg(windows)]
        assert!(roots
            .iter()
            .skip(1)
            .all(|(label, path)| { label.len() == 3 && label.ends_with(":\\") && path == label }));
    }

    #[test]
    fn local_copy_recurses_and_renames_same_folder_copies() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let base =
            std::env::temp_dir().join(format!("rshell-local-copy-{}-{unique}", std::process::id()));
        let source = base.join("source");
        let nested = source.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(source.join("a.txt"), b"alpha").unwrap();
        std::fs::write(nested.join("b.txt"), b"bravo").unwrap();

        copy_paths_to_directory(
            std::slice::from_ref(&source),
            &base,
            TransferConflict::Rename,
        )
        .unwrap();
        copy_paths_to_directory(
            std::slice::from_ref(&source),
            &base,
            TransferConflict::Overwrite,
        )
        .unwrap();

        assert_eq!(
            std::fs::read(base.join("source/nested/b.txt")).unwrap(),
            b"bravo"
        );
        assert_eq!(
            std::fs::read(base.join("source (1)/a.txt")).unwrap(),
            b"alpha"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
