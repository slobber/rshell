#[cfg(windows)]
mod platform {
    use std::io::{Read as _, Seek as _, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use ironrdp_client::rdp::{CliprdrBackendFactory, RdpInputSender};
    use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy, CliprdrBackend};
    use ironrdp_cliprdr::pdu::{
        ClipboardFileAttributes, ClipboardFormat, ClipboardFormatId, ClipboardFormatName,
        ClipboardGeneralCapabilityFlags, FileContentsFlags, FileContentsRequest,
        FileContentsResponse, FileDescriptor, FormatDataRequest, FormatDataResponse, LockDataId,
    };
    use ironrdp_cliprdr_native::WinClipboard;
    use ironrdp_core::impl_as_any;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{
        GlobalFree, FALSE, HGLOBAL, HANDLE, HWND, LPARAM, TRUE, WPARAM,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, EnumThreadWindows, GetClassNameW, GetMessageW, PostMessageW,
        PostThreadMessageW, TranslateMessage, MSG, WM_ACTIVATEAPP, WM_QUIT,
    };

    type FileEntry = (FileDescriptor, PathBuf);

    const INCOMING_CHUNK_BYTES: u32 = 1024 * 1024;
    const MAX_INCOMING_FILE_BYTES: u64 = 512 * 1024 * 1024;
    const MAX_INCOMING_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
    const CF_HDROP_FORMAT: u32 = 15;
    const DROPFILES_SIZE: usize = 20;

    #[derive(Debug)]
    struct IncomingFile {
        remote_index: usize,
        path: PathBuf,
        size: Option<u64>,
        received: Vec<u8>,
    }

    #[derive(Debug)]
    struct IncomingTransfer {
        files: Vec<IncomingFile>,
        directories: Vec<PathBuf>,
        current: usize,
        stream_id: u32,
        requested: u32,
        data_id: Option<u32>,
    }

    #[derive(Debug, Default)]
    struct FileState {
        ready: bool,
        files: Vec<FileEntry>,
        incoming: Option<IncomingTransfer>,
        incoming_dir: Option<PathBuf>,
    }

    type SharedFiles = Arc<Mutex<FileState>>;

    #[cfg(debug_assertions)]
    fn probe_log(message: &str) {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("rshell-clipboard.log"))
        {
            let _ = writeln!(file, "{message}");
        }
    }

    #[cfg(not(debug_assertions))]
    fn probe_log(_message: &str) {}

    fn message_kind(message: &ClipboardMessage) -> String {
        match message {
            ClipboardMessage::SendInitiateCopy(formats) => {
                format!("SendInitiateCopy({} formats)", formats.len())
            }
            ClipboardMessage::SendFormatData(_) => "SendFormatData".to_owned(),
            ClipboardMessage::SendInitiatePaste(_) => "SendInitiatePaste".to_owned(),
            ClipboardMessage::SendFileContentsRequest(_) => "SendFileContentsRequest".to_owned(),
            ClipboardMessage::SendFileContentsResponse(_) => "SendFileContentsResponse".to_owned(),
            ClipboardMessage::SendInitiateFileCopy(files) => {
                format!("SendInitiateFileCopy({} files)", files.len())
            }
            ClipboardMessage::Error(_) => "Error".to_owned(),
        }
    }

    #[derive(Debug, Clone)]
    struct ClipboardProxy {
        input: RdpInputSender,
        files: SharedFiles,
    }

    impl ClipboardProxy {
        fn send(&self, message: ClipboardMessage) {
            probe_log(&message_kind(&message));
            if self.input.send_clipboard(message).is_err() {
                eprintln!("RDP clipboard channel closed");
            }
        }

        fn incoming_dir(&self) -> Option<PathBuf> {
            self.files
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .incoming_dir
                .clone()
        }
    }

    impl ClipboardMessageProxy for ClipboardProxy {
        fn send_clipboard_message(&self, message: ClipboardMessage) {
            if let ClipboardMessage::SendInitiateCopy(formats) = &message {
                probe_log(&format!(
                    "formats: {:?}",
                    formats
                        .iter()
                        .map(|format| format.id().value())
                        .collect::<Vec<_>>()
                ));
                if formats
                    .iter()
                    .any(|format| format.id() == ClipboardFormatId::CF_HDROP)
                {
                    let entries = read_clipboard_files();
                    if entries.is_empty() {
                        self.send(message);
                        return;
                    }
                    if let Some(dir) = self.incoming_dir() {
                        if entries.iter().all(|(_, path)| path.starts_with(&dir)) {
                            // Clipboard was filled by a remote file paste; do not
                            // announce it back and start an upload loop.
                            probe_log("suppressed local echo of remote file clipboard");
                            return;
                        }
                    }
                    let (ready, descriptors) = {
                        let mut state =
                            self.files.lock().unwrap_or_else(|error| error.into_inner());
                        state.files = entries;
                        (
                            state.ready,
                            state
                                .files
                                .iter()
                                .map(|(descriptor, _)| descriptor.clone())
                                .collect::<Vec<_>>(),
                        )
                    };
                    if ready {
                        self.send(ClipboardMessage::SendInitiateFileCopy(descriptors));
                        return;
                    }
                    let filtered = formats
                        .iter()
                        .filter(|format| format.id() != ClipboardFormatId::CF_HDROP)
                        .cloned()
                        .collect::<Vec<_>>();
                    self.send(ClipboardMessage::SendInitiateCopy(filtered));
                    return;
                }
            }
            self.send(message);
        }
    }

    fn read_clipboard_files() -> Vec<FileEntry> {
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
                return Vec::new();
            }
            let Ok(handle) = GetClipboardData(CF_HDROP_FORMAT) else {
                let _ = CloseClipboard();
                return Vec::new();
            };
            let hglobal = HGLOBAL(handle.0);
            let pointer = GlobalLock(hglobal);
            if pointer.is_null() {
                let _ = CloseClipboard();
                return Vec::new();
            }
            let size = GlobalSize(hglobal);
            let data = std::slice::from_raw_parts(pointer.cast::<u8>(), size);
            let paths = parse_drop_files(data);
            let _ = GlobalUnlock(hglobal);
            let _ = CloseClipboard();
            let mut entries = Vec::new();
            for path in paths {
                collect_clipboard_path(&path, None, &mut entries);
            }
            entries
        }
    }

    fn parse_drop_files(data: &[u8]) -> Vec<PathBuf> {
        if data.len() < 20 {
            return Vec::new();
        }
        let offset = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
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

    fn collect_clipboard_path(path: &Path, relative: Option<&str>, out: &mut Vec<FileEntry>) {
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            return;
        };
        if metadata.file_type().is_symlink() {
            return;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let mut descriptor = FileDescriptor::new(name);
        if let Some(relative) = relative.filter(|relative| !relative.is_empty()) {
            descriptor = descriptor.with_relative_path(relative);
        }
        let mut attributes = ClipboardFileAttributes::ARCHIVE;
        if metadata.permissions().readonly() {
            attributes |= ClipboardFileAttributes::READONLY;
        }
        if metadata.is_dir() {
            out.push((
                descriptor
                    .with_attributes(attributes | ClipboardFileAttributes::DIRECTORY)
                    .with_file_size(0),
                path.to_path_buf(),
            ));
            let Ok(children) = std::fs::read_dir(path) else {
                return;
            };
            let mut children = children.flatten().collect::<Vec<_>>();
            children.sort_by_key(|entry| entry.file_name());
            let child_relative = match relative {
                Some(relative) if !relative.is_empty() => format!("{relative}\\{name}"),
                _ => name.to_owned(),
            };
            for child in children {
                collect_clipboard_path(&child.path(), Some(&child_relative), out);
            }
            return;
        }
        if !metadata.is_file() {
            return;
        }
        let mut descriptor = descriptor
            .with_attributes(attributes)
            .with_file_size(metadata.len());
        if let Some(write_time) = metadata.modified().ok().and_then(system_time_to_filetime) {
            descriptor = descriptor.with_last_write_time(write_time);
        }
        out.push((descriptor, path.to_path_buf()));
    }

    fn system_time_to_filetime(time: SystemTime) -> Option<u64> {
        let since_epoch = time.duration_since(UNIX_EPOCH).ok()?;
        Some(
            since_epoch.as_secs() * 10_000_000
                + u64::from(since_epoch.subsec_nanos()) / 100
                + 116_444_736_000_000_000,
        )
    }

    fn serve_file(
        request: &FileContentsRequest,
        files: &[FileEntry],
    ) -> FileContentsResponse<'static> {
        let Ok(index) = usize::try_from(request.index) else {
            return FileContentsResponse::new_error(request.stream_id);
        };
        let Some((_, path)) = files.get(index) else {
            return FileContentsResponse::new_error(request.stream_id);
        };
        let Ok(metadata) = std::fs::metadata(path) else {
            return FileContentsResponse::new_error(request.stream_id);
        };
        if metadata.is_dir() {
            return FileContentsResponse::new_error(request.stream_id);
        }
        if request.flags.contains(FileContentsFlags::SIZE) {
            return FileContentsResponse::new_size_response(request.stream_id, metadata.len());
        }
        const MAX_CHUNK_BYTES: u32 = 4 * 1024 * 1024;
        let read_len = request.requested_size.min(MAX_CHUNK_BYTES);
        let Ok(mut file) = std::fs::File::open(path) else {
            return FileContentsResponse::new_error(request.stream_id);
        };
        if file.seek(SeekFrom::Start(request.position)).is_err() {
            return FileContentsResponse::new_error(request.stream_id);
        }
        let mut buffer = Vec::new();
        if file
            .take(u64::from(read_len))
            .read_to_end(&mut buffer)
            .is_err()
        {
            return FileContentsResponse::new_error(request.stream_id);
        }
        FileContentsResponse::new_data_response(request.stream_id, buffer)
    }

    fn incoming_relative_path(descriptor: &FileDescriptor) -> Option<PathBuf> {
        let name = descriptor.name.trim();
        if !safe_component(name) {
            return None;
        }
        let mut path = PathBuf::new();
        if let Some(relative) = descriptor.relative_path.as_deref() {
            for part in relative.split(['\\', '/']) {
                if !safe_component(part) {
                    return None;
                }
                path.push(part);
            }
        }
        path.push(name);
        Some(path)
    }

    fn safe_component(component: &str) -> bool {
        !component.is_empty()
            && component != "."
            && component != ".."
            && !component.contains(['\\', '/', ':'])
            && !ironrdp_cliprdr::is_windows_device_name(component)
    }

    fn write_incoming_file(file: &mut IncomingFile) -> bool {
        let mut written = false;
        if let Some(parent) = file.path.parent() {
            if std::fs::create_dir_all(parent).is_ok() {
                written = std::fs::write(&file.path, &file.received).is_ok();
            }
        }
        file.received.clear();
        written
    }

    fn set_clipboard_files(paths: &[PathBuf]) -> bool {
        use std::os::windows::ffi::OsStrExt;
        if paths.is_empty() {
            return false;
        }
        let mut wide = Vec::new();
        for path in paths {
            wide.extend(path.as_os_str().encode_wide());
            wide.push(0);
        }
        wide.push(0);
        let bytes = DROPFILES_SIZE + wide.len() * 2;
        unsafe {
            let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
                return false;
            };
            let pointer = GlobalLock(memory);
            if pointer.is_null() {
                let _ = GlobalFree(Some(memory));
                return false;
            }
            let base = pointer.cast::<u8>();
            std::ptr::write_bytes(base, 0, DROPFILES_SIZE);
            std::ptr::write_unaligned(base.cast::<u32>(), DROPFILES_SIZE as u32);
            std::ptr::write_unaligned(base.add(16).cast::<i32>(), 1);
            std::ptr::copy_nonoverlapping(
                wide.as_ptr(),
                base.add(DROPFILES_SIZE).cast::<u16>(),
                wide.len(),
            );
            let _ = GlobalUnlock(memory);
            for _ in 0..10 {
                if OpenClipboard(None).is_ok() {
                    let mut delivered = false;
                    if EmptyClipboard().is_ok()
                        && SetClipboardData(CF_HDROP_FORMAT, Some(HANDLE(memory.0))).is_ok()
                    {
                        delivered = true;
                    }
                    let _ = CloseClipboard();
                    if delivered {
                        probe_log(&format!("set clipboard to {} remote files", paths.len()));
                        return true;
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = GlobalFree(Some(memory));
            false
        }
    }

    #[derive(Debug)]
    struct FileBackend {
        inner: Box<dyn CliprdrBackend>,
        proxy: ClipboardProxy,
        files: SharedFiles,
    }

    impl_as_any!(FileBackend);

    impl FileBackend {
        fn begin_incoming(&self, files: &[FileDescriptor], clip_data_id: Option<u32>) {
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_millis())
                .unwrap_or_default();
            let directory = std::env::temp_dir().join(format!(
                "rshell-rdp-paste-{}-{timestamp}",
                std::process::id()
            ));
            if std::fs::create_dir_all(&directory).is_err() {
                return;
            }
            let mut incoming = Vec::new();
            let mut directories = Vec::new();
            let mut total = 0_u64;
            for (index, descriptor) in files.iter().enumerate() {
                let Some(relative) = incoming_relative_path(descriptor) else {
                    continue;
                };
                let path = directory.join(relative);
                let is_directory = descriptor
                    .attributes
                    .is_some_and(|attributes| attributes.contains(ClipboardFileAttributes::DIRECTORY));
                if is_directory {
                    let _ = std::fs::create_dir_all(&path);
                    directories.push(path);
                    continue;
                }
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let size = descriptor.file_size;
                if size.is_some_and(|size| size > MAX_INCOMING_FILE_BYTES) {
                    continue;
                }
                total = total.saturating_add(size.unwrap_or(0));
                if total > MAX_INCOMING_TOTAL_BYTES {
                    break;
                }
                incoming.push(IncomingFile {
                    remote_index: index,
                    path,
                    size,
                    received: Vec::new(),
                });
            }
            if incoming.is_empty() && directories.is_empty() {
                let _ = std::fs::remove_dir_all(&directory);
                return;
            }
            let mut state = self.files.lock().unwrap_or_else(|error| error.into_inner());
            if state.incoming.is_some() {
                let _ = std::fs::remove_dir_all(&directory);
                return;
            }
            state.incoming_dir = Some(directory);
            state.incoming = Some(IncomingTransfer {
                files: incoming,
                directories,
                current: 0,
                stream_id: 10_000,
                requested: 0,
                data_id: clip_data_id,
            });
            drop(state);
            self.advance_incoming();
        }

        fn advance_incoming(&self) {
            match self.next_incoming_request() {
                Some(request) => self
                    .proxy
                    .send(ClipboardMessage::SendFileContentsRequest(request)),
                None => self.finish_incoming(),
            }
        }

        fn next_incoming_request(&self) -> Option<FileContentsRequest> {
            let mut state = self.files.lock().unwrap_or_else(|error| error.into_inner());
            let transfer = state.incoming.as_mut()?;
            loop {
                let Some(file) = transfer.files.get_mut(transfer.current) else {
                    return None;
                };
                let received = file.received.len() as u64;
                if file.size.is_some_and(|size| received >= size) {
                    write_incoming_file(file);
                    transfer.current += 1;
                    continue;
                }
                let remaining = file
                    .size
                    .map(|size| size.saturating_sub(received))
                    .unwrap_or(u64::from(INCOMING_CHUNK_BYTES));
                let request_size = remaining
                    .min(u64::from(INCOMING_CHUNK_BYTES))
                    .max(1) as u32;
                transfer.stream_id = transfer.stream_id.wrapping_add(1);
                transfer.requested = request_size;
                return Some(FileContentsRequest {
                    stream_id: transfer.stream_id,
                    index: file.remote_index as i32,
                    flags: FileContentsFlags::RANGE,
                    position: received,
                    requested_size: request_size,
                    data_id: transfer.data_id,
                });
            }
        }

        fn finish_incoming(&self) {
            let paths = {
                let mut state = self.files.lock().unwrap_or_else(|error| error.into_inner());
                let Some(transfer) = state.incoming.take() else {
                    return;
                };
                let file_paths = transfer
                    .files
                    .into_iter()
                    .map(|file| file.path)
                    .filter(|path| path.is_file())
                    .collect::<Vec<_>>();
                let mut empty_directories = transfer
                    .directories
                    .into_iter()
                    .filter(|directory| {
                        !file_paths
                            .iter()
                            .any(|file| file.starts_with(directory))
                    })
                    .collect::<Vec<_>>();
                empty_directories.sort();
                let mut top_level = Vec::new();
                for directory in empty_directories {
                    if !top_level
                        .iter()
                        .any(|parent| directory.starts_with(parent))
                    {
                        top_level.push(directory);
                    }
                }
                let mut paths = file_paths;
                paths.extend(top_level);
                paths
            };
            if !paths.is_empty() {
                set_clipboard_files(&paths);
            }
        }

        fn abort_incoming(&self) {
            let mut state = self.files.lock().unwrap_or_else(|error| error.into_inner());
            state.incoming = None;
            if let Some(directory) = state.incoming_dir.take() {
                let _ = std::fs::remove_dir_all(directory);
            }
        }
    }

    impl CliprdrBackend for FileBackend {
        fn temporary_directory(&self) -> &str {
            self.inner.temporary_directory()
        }

        fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
            self.inner.client_capabilities()
                | ClipboardGeneralCapabilityFlags::STREAM_FILECLIP_ENABLED
        }

        fn on_ready(&mut self) {
            self.inner.on_ready();
            let descriptors = {
                let mut state = self.files.lock().unwrap_or_else(|error| error.into_inner());
                state.ready = true;
                state
                    .files
                    .iter()
                    .map(|(descriptor, _)| descriptor.clone())
                    .collect::<Vec<_>>()
            };
            if !descriptors.is_empty() {
                self.proxy
                    .send(ClipboardMessage::SendInitiateFileCopy(descriptors));
            }
        }

        fn on_request_format_list(&mut self) {
            self.inner.on_request_format_list();
        }

        fn on_format_list_response(&mut self, ok: bool) {
            self.inner.on_format_list_response(ok);
        }

        fn on_process_negotiated_capabilities(
            &mut self,
            capabilities: ClipboardGeneralCapabilityFlags,
        ) {
            self.inner.on_process_negotiated_capabilities(capabilities);
        }

        fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
            self.inner.on_remote_copy(available_formats);
            let Some(file_format) = available_formats.iter().find(|format| {
                format
                    .name
                    .as_ref()
                    .is_some_and(|name| name.value() == ClipboardFormatName::FILE_LIST.value())
            }) else {
                return;
            };
            let file_format_id = file_format.id;
            let busy = self
                .files
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .incoming
                .is_some();
            if busy {
                return;
            }
            self.proxy
                .send(ClipboardMessage::SendInitiatePaste(file_format_id));
        }

        fn on_remote_file_list(&mut self, files: &[FileDescriptor], clip_data_id: Option<u32>) {
            self.begin_incoming(files, clip_data_id);
        }

        fn on_format_data_request(&mut self, request: FormatDataRequest) {
            self.inner.on_format_data_request(request);
        }

        fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
            self.inner.on_format_data_response(response);
        }

        fn on_file_contents_request(&mut self, request: FileContentsRequest) {
            let response = {
                let state = self.files.lock().unwrap_or_else(|error| error.into_inner());
                serve_file(&request, &state.files)
            };
            self.proxy
                .send(ClipboardMessage::SendFileContentsResponse(response));
        }

        fn on_file_contents_response(&mut self, response: FileContentsResponse<'_>) {
            let expected = {
                let state = self.files.lock().unwrap_or_else(|error| error.into_inner());
                state
                    .incoming
                    .as_ref()
                    .is_some_and(|transfer| transfer.stream_id == response.stream_id())
            };
            if !expected {
                self.inner.on_file_contents_response(response);
                return;
            }
            if response.is_error() {
                probe_log("remote file fetch failed");
                self.abort_incoming();
                return;
            }
            let finished = {
                let mut state = self.files.lock().unwrap_or_else(|error| error.into_inner());
                let Some(transfer) = state.incoming.as_mut() else {
                    return;
                };
                let Some(file) = transfer.files.get_mut(transfer.current) else {
                    return;
                };
                let data = response.data();
                let short_response = data.len() < transfer.requested as usize;
                file.received.extend_from_slice(data);
                if file.size.is_none() && short_response {
                    file.size = Some(file.received.len() as u64);
                }
                if file.received.len() as u64 > MAX_INCOMING_FILE_BYTES {
                    drop(state);
                    self.abort_incoming();
                    return;
                }
                if file.size.is_some_and(|size| file.received.len() as u64 >= size)
                    || short_response
                {
                    write_incoming_file(file);
                    transfer.current += 1;
                }
                transfer.current >= transfer.files.len()
            };
            if finished {
                self.finish_incoming();
            } else {
                self.advance_incoming();
            }
        }

        fn on_lock(&mut self, data_id: LockDataId) {
            self.inner.on_lock(data_id);
        }

        fn on_unlock(&mut self, data_id: LockDataId) {
            self.inner.on_unlock(data_id);
        }

        fn on_outgoing_locks_cleared(&mut self, data_ids: &[LockDataId]) {
            self.inner.on_outgoing_locks_cleared(data_ids);
        }

        fn on_outgoing_locks_expired(&mut self, data_ids: &[LockDataId]) {
            self.inner.on_outgoing_locks_expired(data_ids);
        }

        fn now_ms(&self) -> u64 {
            self.inner.now_ms()
        }
    }

    struct FileFactory {
        inner: Box<dyn CliprdrBackendFactory + Send>,
        proxy: ClipboardProxy,
        files: SharedFiles,
    }

    impl CliprdrBackendFactory for FileFactory {
        fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
            Box::new(FileBackend {
                inner: self.inner.build_cliprdr_backend(),
                proxy: self.proxy.clone(),
                files: Arc::clone(&self.files),
            })
        }
    }

    pub struct ClipboardHost {
        thread_id: u32,
    }

    unsafe extern "system" fn find_clipboard_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let target = unsafe { &mut *(lparam.0 as *mut Option<HWND>) };
        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut class) };
        if len > 0 && String::from_utf16_lossy(&class[..len as usize]) == "IronRDPClipboardMonitor"
        {
            *target = Some(hwnd);
            return FALSE;
        }
        TRUE
    }

    fn force_inactive_clipboard_window(thread_id: u32) {
        let mut target: Option<HWND> = None;
        unsafe {
            let _ = EnumThreadWindows(
                thread_id,
                Some(find_clipboard_window),
                LPARAM(&mut target as *mut _ as isize),
            );
        }
        if let Some(hwnd) = target {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_ACTIVATEAPP, WPARAM(0), LPARAM(0));
            }
        }
    }

    impl Drop for ClipboardHost {
        fn drop(&mut self) {
            probe_log(&format!("clipboard host drop thread={}", self.thread_id));
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn start(
        input: RdpInputSender,
    ) -> Result<(Box<dyn CliprdrBackendFactory + Send>, ClipboardHost), String> {
        let files: SharedFiles = Arc::new(Mutex::new(FileState::default()));
        let proxy = ClipboardProxy {
            input,
            files: Arc::clone(&files),
        };
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("rshell-rdp-clipboard".to_owned())
            .spawn(move || {
                let clipboard = match WinClipboard::new(proxy.clone()) {
                    Ok(clipboard) => clipboard,
                    Err(error) => {
                        probe_log(&format!("WinClipboard::new failed: {error}"));
                        let _ = ready_tx.send(Err(format!("RDP clipboard init failed: {error}")));
                        return;
                    }
                };
                let factory: Box<dyn CliprdrBackendFactory + Send> = Box::new(FileFactory {
                    inner: clipboard.backend_factory(),
                    proxy,
                    files,
                });
                let thread_id = unsafe { GetCurrentThreadId() };
                force_inactive_clipboard_window(thread_id);
                probe_log(&format!("clipboard host started thread={thread_id}"));
                if ready_tx.send(Ok((factory, thread_id))).is_err() {
                    return;
                }
                let mut message = MSG::default();
                probe_log("clipboard host message loop entered");
                while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                probe_log("clipboard host message loop exited");
                drop(clipboard);
            })
            .map_err(|error| format!("Could not start RDP clipboard thread: {error}"))?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok((factory, thread_id))) => Ok((factory, ClipboardHost { thread_id })),
            Ok(Err(error)) => Err(error),
            Err(_) => Err("RDP clipboard thread did not initialize".to_owned()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn scratch_dir() -> PathBuf {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default();
            let directory = std::env::temp_dir().join(format!(
                "rshell-clip-test-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&directory).unwrap();
            directory
        }

        #[test]
        fn parses_wide_drop_files() {
            let mut data = Vec::new();
            data.extend_from_slice(&(DROPFILES_SIZE as u32).to_le_bytes());
            data.extend_from_slice(&[0u8; 12]);
            data.extend_from_slice(&1i32.to_le_bytes());
            for path in ["C:\\a.txt", "C:\\b c.txt"] {
                for unit in path.encode_utf16() {
                    data.extend_from_slice(&unit.to_le_bytes());
                }
                data.extend_from_slice(&0u16.to_le_bytes());
            }
            data.extend_from_slice(&0u16.to_le_bytes());
            assert_eq!(
                parse_drop_files(&data),
                vec![PathBuf::from("C:\\a.txt"), PathBuf::from("C:\\b c.txt")]
            );
        }

        #[test]
        fn sanitizes_incoming_paths() {
            let mut descriptor = FileDescriptor::new("a.txt");
            descriptor.relative_path = Some("dir\\sub".to_owned());
            assert_eq!(
                incoming_relative_path(&descriptor),
                Some(PathBuf::from("dir\\sub\\a.txt"))
            );

            let mut traversal = FileDescriptor::new("a.txt");
            traversal.relative_path = Some("..".to_owned());
            assert_eq!(incoming_relative_path(&traversal), None);

            let separator = FileDescriptor::new("..\\evil");
            assert_eq!(incoming_relative_path(&separator), None);
            assert_eq!(incoming_relative_path(&FileDescriptor::new("CON")), None);
        }

        #[test]
        fn collects_folders_recursively_with_relative_paths() {
            let root = scratch_dir();
            let sub = root.join("sub");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(root.join("a.txt"), b"a").unwrap();
            std::fs::write(sub.join("b.txt"), b"bb").unwrap();

            let mut entries = Vec::new();
            collect_clipboard_path(&root, None, &mut entries);
            let root_name = root.file_name().unwrap().to_str().unwrap().to_owned();
            assert!(entries.iter().any(|(descriptor, path)| {
                path == &sub
                    && descriptor
                        .attributes
                        .is_some_and(|attributes| {
                            attributes.contains(ClipboardFileAttributes::DIRECTORY)
                        })
            }));
            assert!(entries.iter().any(|(descriptor, _)| {
                descriptor.name == "b.txt"
                    && descriptor.relative_path.as_deref()
                        == Some(format!("{root_name}\\sub").as_str())
            }));
            assert!(entries.iter().any(|(descriptor, _)| {
                descriptor.name == "a.txt" && descriptor.relative_path.as_deref() == Some(&root_name)
            }));
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[cfg(windows)]
pub use platform::{start, ClipboardHost};

#[cfg(not(windows))]
#[derive(Default)]
pub struct ClipboardHost;
