use std::collections::HashMap;
use std::time::Instant;

use crate::domain::{
    AuthKind, BastionKind, ConnectionBackend, DropZone, HostOs, KeySource,
};
use crate::ssh::bastion::BastionPhase;
use crate::ssh::FileHashes;
use crate::storage::CommandHistoryEntry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarTab {
    Hosts,
    Tunnels,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostDialogTab {
    #[default]
    Basic,
    Advanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    Appearance,
    Terminal,
    Shortcuts,
    Sessions,
    System,
    Security,
}

impl SettingsSection {
    pub const ALL: [Self; 6] = [
        Self::Appearance,
        Self::Terminal,
        Self::Shortcuts,
        Self::Sessions,
        Self::System,
        Self::Security,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Terminal => "terminal",
            Self::Shortcuts => "shortcuts",
            Self::Sessions => "sessions",
            Self::System => "system",
            Self::Security => "security",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Terminal => "terminal",
            Self::Shortcuts => "shortcuts",
            Self::Sessions => "settings_sessions",
            Self::System => "settings_system",
            Self::Security => "settings_security",
        }
    }

    pub fn description_key(self) -> &'static str {
        match self {
            Self::Appearance => "settings_appearance_desc",
            Self::Terminal => "settings_terminal_desc",
            Self::Shortcuts => "settings_shortcuts_desc",
            Self::Sessions => "settings_sessions_desc",
            Self::System => "settings_system_desc",
            Self::Security => "settings_security_desc",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleTab {
    Logs,
    Transfers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogSelection {
    pub anchor_row: usize,
    pub cursor_row: usize,
}

impl LogSelection {
    pub fn ordered(self) -> (usize, usize) {
        if self.anchor_row <= self.cursor_row {
            (self.anchor_row, self.cursor_row)
        } else {
            (self.cursor_row, self.anchor_row)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppLock {
    Unlocked,
    Locked,
    CredentialsLost,
}

#[derive(Clone, Debug)]
pub struct HostDraft {
    pub editing_id: Option<u64>,
    pub title: String,
    pub name: String,
    pub backend: ConnectionBackend,
    pub os: HostOs,
    pub wsl_distro: String,
    pub ip: String,
    pub port: String,
    pub user: String,
    pub auth: AuthKind,
    pub key_source: KeySource,
    pub key_id: Option<u64>,
    pub secret: String,
    pub folder_id: Option<u64>,
    pub gateway: String,
    pub jump_host_id: Option<u64>,
    pub bastion_kind: BastionKind,
    pub bastion_id: Option<u64>,
    pub asset_selector: String,
    pub ready_pattern: String,
    pub environment: String,
    pub note: String,
    pub startup_command: String,
    pub env_vars: String,
    pub color: Option<[u8; 3]>,
    pub keep_alive: String,
    pub tab: HostDialogTab,
    pub quick: bool,
    pub connect_after_save: bool,
}

impl Default for HostDraft {
    fn default() -> Self {
        Self {
            editing_id: None,
            title: String::new(),
            name: String::new(),
            backend: ConnectionBackend::Ssh,
            os: HostOs::Unknown,
            wsl_distro: String::new(),
            ip: String::new(),
            port: "22".to_owned(),
            user: "root".to_owned(),
            auth: AuthKind::Key,
            key_source: KeySource::FileSystem,
            key_id: None,
            secret: "~/.ssh/id_ed25519".to_owned(),
            folder_id: None,
            gateway: "direct".to_owned(),
            jump_host_id: None,
            bastion_kind: BastionKind::Disabled,
            bastion_id: None,
            asset_selector: String::new(),
            ready_pattern: String::new(),
            environment: "LOCAL".to_owned(),
            note: String::new(),
            startup_command: String::new(),
            env_vars: String::new(),
            color: None,
            keep_alive: "30".to_owned(),
            tab: HostDialogTab::Basic,
            quick: false,
            connect_after_save: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FolderDraft {
    pub name: String,
    pub parent_id: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct CommandHistoryDialog {
    pub tab_id: u64,
    pub query: String,
    pub entries: Vec<CommandHistoryEntry>,
    pub current_session_uid: String,
    pub host_ip: String,
    pub user: String,
    pub cwd: String,
    pub same_path_only: bool,
    pub selections: HashMap<String, usize>,
}

#[derive(Clone, Debug)]
pub struct EditorDialog {
    pub path: String,
    pub remote: bool,
    pub tab_id: Option<u64>,
    pub content: String,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct ChmodDialog {
    pub path: String,
    pub mode: String,
    pub tab_id: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashAlgorithm {
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Clone, Debug)]
pub struct HashDialog {
    pub path: String,
    pub hashes: Option<FileHashes>,
    pub copied: Option<(HashAlgorithm, Instant)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpFileOperation {
    NewFolder,
    Rename,
    Delete,
}

#[derive(Clone, Debug)]
pub struct SftpFileDialog {
    pub tab_id: u64,
    pub session_id: Option<u64>,
    pub remote: bool,
    pub operation: SftpFileOperation,
    pub directory: String,
    pub item_name: String,
    pub name_input: String,
    pub is_dir: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TabDrag {
    pub tab_id: u64,
    pub source_pane: u64,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeItem {
    Host(u64),
    Folder(u64),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LatencySample {
    pub last_ms: u32,
    pub jitter_ms: u32,
}

#[derive(Clone, Debug)]
pub struct BastionStatus {
    pub phase: BastionPhase,
    pub reason: Option<String>,
    pub paused: bool,
}

#[derive(Clone, Debug)]
pub struct TreeRename {
    pub item: TreeItem,
    pub value: String,
    pub just_started: bool,
}

#[derive(Clone, Debug)]
pub struct HostTreeDrag {
    pub item: TreeItem,
    pub title: String,
}

#[derive(Clone, Copy, Debug)]
pub struct DropTarget {
    pub pane_id: u64,
    pub zone: DropZone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityAction {
    Set,
    Change,
    Remove,
}

#[derive(Clone, Debug)]
pub struct FontCache {
    pub ui_font: String,
    pub terminal_font: String,
}
