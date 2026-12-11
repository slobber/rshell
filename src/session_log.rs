use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use rusqlite::Connection;

use crate::storage::{ensure_session_log_schema, SessionLogEntry, SessionLogRecord};

const ROTATE_BYTES: u64 = 10 * 1024 * 1024;
const FLUSH_BYTES: usize = 64 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024;

enum LogCommand {
    Start {
        tab_id: u64,
        session_uid: String,
        name: String,
        ip: String,
        username: String,
        address: String,
    },
    Data {
        tab_id: u64,
        bytes: Vec<u8>,
    },
    Stop {
        tab_id: u64,
    },
    StopAll,
}

pub struct SessionLogger {
    tx: Option<Sender<LogCommand>>,
    handle: Option<thread::JoinHandle<()>>,
    directory: PathBuf,
}

impl SessionLogger {
    pub fn new(directory: PathBuf, database_path: PathBuf) -> Self {
        let thread_directory = directory.clone();
        let (tx, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("rshell-session-log".to_owned())
            .spawn(move || run_logger(rx, thread_directory, database_path))
            .ok();
        Self {
            tx: Some(tx),
            handle,
            directory,
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        tab_id: u64,
        session_uid: &str,
        name: &str,
        ip: &str,
        username: &str,
        address: &str,
    ) {
        self.send(LogCommand::Start {
            tab_id,
            session_uid: session_uid.to_owned(),
            name: name.to_owned(),
            ip: ip.to_owned(),
            username: username.to_owned(),
            address: address.to_owned(),
        });
    }

    pub fn data(&self, tab_id: u64, bytes: &[u8]) {
        self.send(LogCommand::Data {
            tab_id,
            bytes: bytes.to_vec(),
        });
    }

    pub fn stop(&self, tab_id: u64) {
        self.send(LogCommand::Stop { tab_id });
    }

    pub fn stop_all(&self) {
        self.send(LogCommand::StopAll);
    }

    fn send(&self, command: LogCommand) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(command);
        }
    }
}

impl Drop for SessionLogger {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_logger(receiver: Receiver<LogCommand>, directory: PathBuf, database_path: PathBuf) {
    let _ = std::fs::create_dir_all(&directory);
    let mut connection = open_database(&database_path);
    let mut logs: HashMap<u64, ActiveLog> = HashMap::new();
    loop {
        let command = match receiver.recv_timeout(Duration::from_millis(500)) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => {
                for log in logs.values_mut() {
                    log.flush_periodic(connection.as_mut());
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match command {
            LogCommand::Start {
                tab_id,
                session_uid,
                name,
                ip,
                username,
                address,
            } => {
                if logs.contains_key(&tab_id) {
                    continue;
                }
                if let Some(log) = ActiveLog::create(
                    &directory,
                    tab_id,
                    session_uid,
                    &name,
                    &ip,
                    &username,
                    &address,
                ) {
                    logs.insert(tab_id, log);
                }
            }
            LogCommand::Data { tab_id, bytes } => {
                if let Some(log) = logs.get_mut(&tab_id) {
                    log.write(&directory, connection.as_mut(), &bytes);
                }
            }
            LogCommand::Stop { tab_id } => {
                if let Some(mut log) = logs.remove(&tab_id) {
                    log.finish(connection.as_mut());
                }
            }
            LogCommand::StopAll => {
                for (_, mut log) in logs.drain() {
                    log.finish(connection.as_mut());
                }
            }
        }
    }
    for (_, mut log) in logs.drain() {
        log.finish(connection.as_mut());
    }
}

fn open_database(path: &Path) -> Option<Connection> {
    let connection = Connection::open(path).ok()?;
    let _ = connection.busy_timeout(std::time::Duration::from_secs(3));
    let _ = connection.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;",
    );
    ensure_session_log_schema(&connection).ok()?;
    Some(connection)
}

struct ActiveLog {
    writer: BufWriter<File>,
    base: String,
    next_index: u32,
    written: u64,
    pending: usize,
    stripper: AnsiStripper,
    session_uid: String,
    host_name: String,
    host_ip: String,
    username: String,
    pending_line: Vec<u8>,
    database_lines: Vec<String>,
    database_bytes: usize,
}

impl ActiveLog {
    #[allow(clippy::too_many_arguments)]
    fn create(
        directory: &Path,
        tab_id: u64,
        session_uid: String,
        name: &str,
        ip: &str,
        username: &str,
        address: &str,
    ) -> Option<Self> {
        let host = sanitize_name(name);
        let timestamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        let base = format!("{timestamp}_{host}_tab{tab_id}");
        let (file, index) = open_indexed(directory, &base, 1)?;
        let mut log = Self {
            writer: BufWriter::new(file),
            base,
            next_index: index + 1,
            written: 0,
            pending: 0,
            stripper: AnsiStripper::default(),
            session_uid,
            host_name: name.to_owned(),
            host_ip: ip.to_owned(),
            username: username.to_owned(),
            pending_line: Vec::new(),
            database_lines: Vec::new(),
            database_bytes: 0,
        };
        let header = format!(
            "=== RShell session log ===\r\nStarted: {}\r\nHost: {name}\r\nAddress: {address}\r\n\r\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        );
        let _ = log.writer.write_all(header.as_bytes());
        log.written = header.len() as u64;
        Some(log)
    }

    fn write(&mut self, directory: &Path, connection: Option<&mut Connection>, bytes: &[u8]) {
        let mut filtered = Vec::with_capacity(bytes.len());
        self.stripper.push(bytes, &mut filtered);
        if filtered.is_empty() {
            return;
        }
        self.queue_database_lines(&filtered);
        if self.written >= ROTATE_BYTES {
            self.rotate(directory);
        }
        if self.writer.write_all(&filtered).is_ok() {
            self.written += filtered.len() as u64;
            self.pending += filtered.len();
            if self.pending >= FLUSH_BYTES {
                let _ = self.writer.flush();
                self.pending = 0;
            }
        }
        if self.database_bytes >= FLUSH_BYTES {
            self.flush_database(connection, false);
        }
    }

    fn queue_database_lines(&mut self, filtered: &[u8]) {
        for &byte in filtered {
            if byte == b'\n' || byte == b'\r' {
                self.flush_pending_line();
            } else {
                self.pending_line.push(byte);
                if self.pending_line.len() >= MAX_LINE_BYTES {
                    self.flush_pending_line();
                }
            }
        }
    }

    fn flush_pending_line(&mut self) {
        if self.pending_line.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.pending_line);
        let line = String::from_utf8_lossy(&bytes).trim_end().to_owned();
        if line.is_empty() {
            return;
        }
        self.database_bytes += line.len();
        self.database_lines.push(line);
    }

    fn flush_database(&mut self, connection: Option<&mut Connection>, include_partial: bool) {
        if include_partial {
            self.flush_pending_line();
        }
        if self.database_lines.is_empty() {
            return;
        }
        let Some(connection) = connection else {
            self.database_lines.clear();
            self.database_bytes = 0;
            return;
        };
        let created_at = chrono::Utc::now();
        let records = self
            .database_lines
            .drain(..)
            .map(|content| SessionLogRecord {
                session_uid: self.session_uid.clone(),
                host_name: self.host_name.clone(),
                host_ip: self.host_ip.clone(),
                username: self.username.clone(),
                content,
                created_at,
            })
            .collect::<Vec<_>>();
        let _ = crate::storage::append_session_log_lines(connection, &records);
        self.database_bytes = 0;
    }

    fn rotate(&mut self, directory: &Path) {
        let _ = self.writer.flush();
        if let Some((file, index)) = open_indexed(directory, &self.base, self.next_index) {
            self.writer = BufWriter::new(file);
            self.next_index = index + 1;
            self.written = 0;
            self.pending = 0;
        }
    }

    fn flush_periodic(&mut self, connection: Option<&mut Connection>) {
        let _ = self.writer.flush();
        self.pending = 0;
        self.flush_database(connection, false);
    }

    fn finish(&mut self, connection: Option<&mut Connection>) {
        let _ = self.writer.flush();
        self.pending = 0;
        self.flush_database(connection, true);
    }
}

fn open_indexed(directory: &Path, base: &str, start: u32) -> Option<(File, u32)> {
    for index in start..start.saturating_add(100) {
        let name = if index <= 1 {
            format!("{base}.log")
        } else {
            format!("{base}-{index}.log")
        };
        match OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(directory.join(name))
        {
            Ok(file) => return Some((file, index)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn sanitize_name(value: &str) -> String {
    let sanitized = value
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let trimmed = sanitized.trim_matches('_');
    if trimmed.is_empty() {
        "session".to_owned()
    } else {
        trimmed.chars().take(60).collect()
    }
}

#[derive(Clone, Copy, Default)]
enum EscapeState {
    #[default]
    Normal,
    Escape,
    EscapeIntermediate,
    Csi,
    Osc,
    OscEscape,
}

#[derive(Default)]
struct AnsiStripper {
    state: EscapeState,
}

impl AnsiStripper {
    fn push(&mut self, bytes: &[u8], output: &mut Vec<u8>) {
        for &byte in bytes {
            match self.state {
                EscapeState::Normal => {
                    if byte == 0x1b {
                        self.state = EscapeState::Escape;
                    } else {
                        output.push(byte);
                    }
                }
                EscapeState::Escape => {
                    self.state = match byte {
                        b'[' => EscapeState::Csi,
                        b']' | b'P' | b'^' | b'_' => EscapeState::Osc,
                        0x20..=0x2f => EscapeState::EscapeIntermediate,
                        _ => EscapeState::Normal,
                    };
                }
                EscapeState::EscapeIntermediate => {
                    if (0x30..=0x7e).contains(&byte) {
                        self.state = EscapeState::Normal;
                    }
                }
                EscapeState::Csi => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.state = EscapeState::Normal;
                    }
                }
                EscapeState::Osc => {
                    if byte == 0x07 {
                        self.state = EscapeState::Normal;
                    } else if byte == 0x1b {
                        self.state = EscapeState::OscEscape;
                    }
                }
                EscapeState::OscEscape => {
                    self.state = if byte == b'\\' {
                        EscapeState::Normal
                    } else {
                        EscapeState::Osc
                    };
                }
            }
        }
    }
}

pub fn export_csv(entries: &[SessionLogEntry], path: &Path) -> Result<(), String> {
    let mut output = String::from("time,host,ip,user,content\r\n");
    for entry in entries {
        let time = entry
            .created_at
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        for field in [
            time.as_str(),
            entry.host_name.as_str(),
            entry.host_ip.as_str(),
            entry.username.as_str(),
            entry.content.as_str(),
        ] {
            output.push_str(&csv_field(field));
            output.push(',');
        }
        output.pop();
        output.push_str("\r\n");
    }
    std::fs::write(path, output).map_err(|error| error.to_string())
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

pub fn prune_files(directory: &Path, cutoff: std::time::SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().map_or(true, |ext| ext != "log") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if modified < cutoff && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub fn open_directory(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = std::process::Command::new("explorer.exe");
        command.arg(path);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = std::process::Command::new("open");
        command.arg(path);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path);
        command
    };
    command.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::{export_csv, prune_files, AnsiStripper, SessionLogger};
    use crate::storage::SessionLogEntry;
    use std::path::PathBuf;

    fn scratch_dir() -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let directory =
            std::env::temp_dir().join(format!("rshell-log-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn ansi_stripper_handles_sequences_split_across_chunks() {
        let mut stripper = AnsiStripper::default();
        let mut output = Vec::new();
        stripper.push(b"\x1b[3", &mut output);
        stripper.push(b"1mred\x1b[0m plain\x1b]0;title\x07!", &mut output);
        assert_eq!(output, b"red plain!");
    }

    #[test]
    fn ansi_stripper_handles_charset_sequences() {
        let mut stripper = AnsiStripper::default();
        let mut output = Vec::new();
        stripper.push(b"\x1b(Bhello", &mut output);
        assert_eq!(output, b"hello");
    }

    #[test]
    fn export_writes_csv_with_escaped_fields() {
        let directory = scratch_dir();
        let path = directory.join("out.csv");
        export_csv(
            &[SessionLogEntry {
                id: 1,
                session_uid: "session-1".to_owned(),
                host_name: "prod,1".to_owned(),
                host_ip: "10.0.0.1".to_owned(),
                username: "root".to_owned(),
                content: "say \"hi\"\nbye".to_owned(),
                created_at: chrono::Utc::now(),
            }],
            &path,
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("time,host,ip,user,content\r\n"));
        assert!(text.contains("\"prod,1\""));
        assert!(text.contains("\"say \"\"hi\"\"\nbye\""));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn prune_deletes_only_old_log_files() {
        let directory = scratch_dir();
        std::fs::write(directory.join("old.log"), b"old").unwrap();
        std::fs::write(directory.join("keep.txt"), b"keep").unwrap();
        let cutoff = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        assert_eq!(prune_files(&directory, cutoff), 1);
        assert!(!directory.join("old.log").exists());
        assert!(directory.join("keep.txt").exists());
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn logger_writes_plain_text_and_strips_ansi() {
        let directory = scratch_dir();
        let database = directory.join("logs.db");
        {
            let logger = SessionLogger::new(directory.clone(), database.clone());
            logger.start(
                7,
                "session-7",
                "prod / node",
                "10.0.0.1",
                "root",
                "root@10.0.0.1:22",
            );
            logger.data(7, b"\x1b[32mhello\x1b[0m\r\n");
            logger.stop(7);
        }
        let entry = std::fs::read_dir(&directory)
            .unwrap()
            .flatten()
            .find(|entry| entry.path().extension().is_some_and(|ext| ext == "log"))
            .expect("a log file");
        let contents = std::fs::read_to_string(entry.path()).unwrap();
        assert!(contents.contains("Host: prod / node"));
        assert!(contents.contains("root@10.0.0.1:22"));
        assert!(contents.contains("hello\r\n"));
        assert!(!contents.contains('\u{1b}'));

        let connection = rusqlite::Connection::open(&database).unwrap();
        let entries = crate::storage::search_session_logs(&connection, "hello", 10).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].session_uid, "session-7");
        assert_eq!(entries[0].host_ip, "10.0.0.1");
        assert_eq!(entries[0].username, "root");

        drop(connection);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
