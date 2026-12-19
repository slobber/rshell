#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
    Transfer,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: String,
    pub level: LogLevel,
    pub message: String,
}

impl LogEntry {
    pub fn now(level: LogLevel, message: impl Into<String>) -> Self {
        Self {
            time: chrono::Local::now().format("%H:%M:%S%.3f").to_string(),
            level,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
    RemoteToRemote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDestination {
    Local,
    LeftRemote,
    RightRemote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferStatus {
    Queued,
    Active,
    Paused,
    Done,
    Failed,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TransferConflict {
    #[default]
    Overwrite,
    Skip,
    Rename,
}

impl TransferConflict {
    pub fn parse(value: &str) -> Self {
        match value {
            "skip" => Self::Skip,
            "rename" => Self::Rename,
            _ => Self::Overwrite,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Overwrite => "overwrite",
            Self::Skip => "skip",
            Self::Rename => "rename",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TransferTask {
    pub id: u64,
    pub tab_id: u64,
    pub name: String,
    pub direction: TransferDirection,
    pub destination_side: TransferDestination,
    pub source: String,
    pub destination: String,
    pub route: TransferRoute,
    pub group_id: u64,
    pub group_name: String,
    pub relative_path: String,
    pub worker_started: bool,
    pub resume_requested: bool,
    pub total_bytes: f64,
    pub transferred_bytes: f64,
    pub speed_bps: f64,
    pub status: TransferStatus,
    pub logged_done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferRoute {
    Upload {
        destination_session_id: u64,
    },
    Download {
        source_session_id: u64,
    },
    Remote {
        source_session_id: u64,
        destination_session_id: u64,
    },
}

impl TransferTask {
    pub fn progress(&self) -> f32 {
        if self.total_bytes <= 0.0 {
            0.0
        } else {
            (self.transferred_bytes / self.total_bytes).clamp(0.0, 1.0) as f32
        }
    }

    pub fn eta(&self) -> String {
        if self.status == TransferStatus::Done {
            "done".to_owned()
        } else if self.speed_bps <= 1.0 {
            "--".to_owned()
        } else {
            format!(
                "{}s",
                ((self.total_bytes - self.transferred_bytes).max(0.0) / self.speed_bps).ceil()
                    as u64
            )
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelState {
    Connecting,
    Online,
    Reconnecting,
    Error,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelKind {
    Local,
    Remote,
    Dynamic,
}

impl TunnelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
            Self::Dynamic => "dynamic",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "remote" => Self::Remote,
            "dynamic" => Self::Dynamic,
            _ => Self::Local,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "L",
            Self::Remote => "R",
            Self::Dynamic => "D",
        }
    }

    pub fn is_dynamic(self) -> bool {
        matches!(self, Self::Dynamic)
    }
}

#[derive(Clone, Debug)]
pub struct TunnelProfile {
    pub id: u64,
    pub host_id: u64,
    pub kind: TunnelKind,
    pub bind_address: String,
    pub bind_port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub auto_start: bool,
}

impl TunnelProfile {
    pub fn display_name(&self) -> String {
        let remote = if self.kind.is_dynamic() {
            "SOCKS5".to_owned()
        } else {
            format!("{}:{}", self.target_host, self.target_port)
        };
        format!(
            "{} {}:{} → {remote}",
            self.kind.label(),
            self.bind_address,
            self.bind_port
        )
    }
}

#[derive(Clone, Debug)]
pub struct Tunnel {
    pub id: u64,
    pub tab_id: u64,
    pub host_id: u64,
    pub profile_id: Option<u64>,
    pub name: String,
    pub kind: String,
    pub local: String,
    pub remote: String,
    pub state: TunnelState,
    pub traffic: String,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
    pub perm: String,
    pub owner: String,
    pub archive: bool,
    pub symlink: bool,
}

impl FileEntry {
    pub fn size_label(&self) -> String {
        if self.is_dir {
            "<DIR>".to_owned()
        } else {
            format_bytes(self.size)
        }
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}
