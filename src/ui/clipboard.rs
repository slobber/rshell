use eframe::egui;
use std::path::{Path, PathBuf};

pub fn copy_text(ctx: &egui::Context, text: String) {
    if let Ok(mut clipboard) = arboard::Clipboard::new() {
        if clipboard.set_text(text.clone()).is_ok() {
            return;
        }
    }
    ctx.copy_text(text);
}

pub fn clipboard_text() -> Option<String> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    clipboard.get_text().ok()
}

#[cfg(windows)]
pub fn copy_files_to_clipboard(paths: &[PathBuf]) -> bool {
    platform::set_clipboard_files(paths)
}

#[cfg(not(windows))]
pub fn copy_files_to_clipboard(_paths: &[PathBuf]) -> bool {
    false
}

pub fn copy_file_to_clipboard(path: &Path) -> bool {
    copy_files_to_clipboard(&[path.to_path_buf()])
}

pub fn clipboard_files() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        platform::clipboard_files()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn clipboard_has_files() -> bool {
    !clipboard_files().is_empty()
}

#[cfg(windows)]
mod platform {
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
        OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    const CF_HDROP: u32 = 15;

    #[derive(Default)]
    struct ClipboardCache {
        initialized: bool,
        sequence: u32,
        paths: Vec<PathBuf>,
    }

    static CACHE: OnceLock<Mutex<ClipboardCache>> = OnceLock::new();

    pub(super) fn clipboard_files() -> Vec<PathBuf> {
        let sequence = unsafe { GetClipboardSequenceNumber() };
        let cache = CACHE.get_or_init(|| Mutex::new(ClipboardCache::default()));
        {
            let cached = cache.lock().unwrap_or_else(|error| error.into_inner());
            if cached.initialized && cached.sequence == sequence {
                return cached.paths.clone();
            }
        }
        let Some(paths) = read_clipboard_files() else {
            return cache
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .paths
                .clone();
        };
        let mut cached = cache.lock().unwrap_or_else(|error| error.into_inner());
        cached.initialized = true;
        cached.sequence = sequence;
        cached.paths = paths.clone();
        paths
    }

    fn remember_files(sequence: u32, paths: &[PathBuf]) {
        let cache = CACHE.get_or_init(|| Mutex::new(ClipboardCache::default()));
        let mut cached = cache.lock().unwrap_or_else(|error| error.into_inner());
        cached.initialized = true;
        cached.sequence = sequence;
        cached.paths = paths.to_vec();
    }

    fn read_clipboard_files() -> Option<Vec<PathBuf>> {
        unsafe {
            let mut opened = false;
            for _ in 0..10 {
                if OpenClipboard(None).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if !opened {
                return None;
            }
            let Ok(handle) = GetClipboardData(CF_HDROP) else {
                let _ = CloseClipboard();
                return Some(Vec::new());
            };
            let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
            let pointer = GlobalLock(hglobal);
            if pointer.is_null() {
                let _ = CloseClipboard();
                return Some(Vec::new());
            }
            let size = GlobalSize(hglobal);
            let data = std::slice::from_raw_parts(pointer.cast::<u8>(), size);
            let paths = parse_drop_files(data)
                .into_iter()
                .filter(|path| path.exists())
                .collect::<Vec<_>>();
            let _ = GlobalUnlock(hglobal);
            let _ = CloseClipboard();
            Some(paths)
        }
    }

    pub(super) fn set_clipboard_files(paths: &[PathBuf]) -> bool {
        let paths = paths
            .iter()
            .filter(|path| path.exists())
            .map(|path| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return false;
        }
        let mut wide = Vec::new();
        for path in &paths {
            wide.extend(path.as_os_str().encode_wide());
            wide.push(0);
        }
        wide.push(0);

        #[repr(C)]
        struct DropFiles {
            p_files: u32,
            x: i32,
            y: i32,
            non_client: i32,
            wide: i32,
        }

        let header_size = std::mem::size_of::<DropFiles>();
        let total_size = header_size + wide.len() * 2;
        let delivered = unsafe {
            let Ok(handle) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_size) else {
                return false;
            };
            let pointer = GlobalLock(handle);
            if pointer.is_null() {
                let _ = GlobalFree(Some(handle));
                return false;
            }
            let header = DropFiles {
                p_files: header_size as u32,
                x: 0,
                y: 0,
                non_client: 0,
                wide: 1,
            };
            std::ptr::copy_nonoverlapping(
                (&header as *const DropFiles).cast::<u8>(),
                pointer.cast::<u8>(),
                header_size,
            );
            std::ptr::copy_nonoverlapping(
                wide.as_ptr().cast::<u8>(),
                pointer.cast::<u8>().add(header_size),
                wide.len() * 2,
            );
            let _ = GlobalUnlock(handle);

            let mut opened = false;
            for _ in 0..10 {
                if OpenClipboard(None).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut delivered = false;
            if opened {
                if EmptyClipboard().is_ok()
                    && SetClipboardData(CF_HDROP, Some(HANDLE(handle.0))).is_ok()
                {
                    delivered = true;
                }
                let _ = CloseClipboard();
            }
            if !delivered {
                let _ = GlobalFree(Some(handle));
            }
            delivered
        };
        if delivered {
            let sequence = unsafe { GetClipboardSequenceNumber() };
            remember_files(sequence, &paths);
        }
        delivered
    }

    fn parse_drop_files(data: &[u8]) -> Vec<PathBuf> {
        if data.len() < 20 {
            return Vec::new();
        }
        let offset = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
        if offset >= data.len() {
            return Vec::new();
        }
        let wide = u32::from_le_bytes([data[16], data[17], data[18], data[19]]) != 0;
        let mut paths = Vec::new();
        if wide {
            let mut current = Vec::new();
            let mut index = offset;
            while index + 2 <= data.len() {
                let unit = u16::from_le_bytes([data[index], data[index + 1]]);
                index += 2;
                if unit == 0 {
                    if current.is_empty() {
                        break;
                    }
                    paths.push(PathBuf::from(String::from_utf16_lossy(&current)));
                    current.clear();
                } else {
                    current.push(unit);
                }
            }
        } else {
            let mut current = Vec::new();
            for &byte in data.iter().skip(offset) {
                if byte == 0 {
                    if current.is_empty() {
                        break;
                    }
                    paths.push(PathBuf::from(
                        String::from_utf8_lossy(&current).into_owned(),
                    ));
                    current.clear();
                } else {
                    current.push(byte);
                }
            }
        }
        paths
    }

    #[cfg(test)]
    pub(super) fn parse_drop_files_for_test(data: &[u8]) -> Vec<PathBuf> {
        parse_drop_files(data)
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn parses_wide_hdrop_paths() {
        let mut data = vec![0_u8; 20];
        data[..4].copy_from_slice(&(20_u32).to_le_bytes());
        data[16..20].copy_from_slice(&(1_i32).to_le_bytes());
        for unit in r"C:\one.txt".encode_utf16().chain([0, 0]) {
            data.extend_from_slice(&unit.to_le_bytes());
        }

        assert_eq!(
            super::platform::parse_drop_files_for_test(&data),
            vec![std::path::PathBuf::from(r"C:\one.txt")]
        );
    }
}
