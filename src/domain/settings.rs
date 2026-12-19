use chrono::{DateTime, Utc};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("light") {
            Self::Light
        } else {
            Self::Dark
        }
    }

    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalColorTheme {
    RShellDark,
    RShellLight,
    SolarizedDark,
    Dracula,
    Paper,
}

impl TerminalColorTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RShellDark => "rshell-dark",
            Self::RShellLight => "rshell-light",
            Self::SolarizedDark => "solarized-dark",
            Self::Dracula => "dracula",
            Self::Paper => "paper",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "rshell-light" => Self::RShellLight,
            "solarized-dark" => Self::SolarizedDark,
            "dracula" => Self::Dracula,
            "paper" => Self::Paper,
            _ => Self::RShellDark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::RShellDark => "RShell Dark",
            Self::RShellLight => "RShell Light",
            Self::SolarizedDark => "Solarized Dark",
            Self::Dracula => "Dracula",
            Self::Paper => "Paper",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightRule {
    pub keyword: String,
    pub color: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    NewTerminalTab,
    NewSftpTab,
    CloseTab,
    NextTab,
    PrevTab,
    TerminalFind,
    QuickOpen,
    Reconnect,
}

impl ShortcutAction {
    pub const ALL: [Self; 8] = [
        Self::NewTerminalTab,
        Self::NewSftpTab,
        Self::CloseTab,
        Self::NextTab,
        Self::PrevTab,
        Self::TerminalFind,
        Self::QuickOpen,
        Self::Reconnect,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::NewTerminalTab => "new_terminal_tab",
            Self::NewSftpTab => "new_sftp_tab",
            Self::CloseTab => "close_tab",
            Self::NextTab => "next_tab",
            Self::PrevTab => "prev_tab",
            Self::TerminalFind => "terminal_find",
            Self::QuickOpen => "quick_open",
            Self::Reconnect => "reconnect",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::NewTerminalTab => "shortcut_new_terminal_tab",
            Self::NewSftpTab => "shortcut_new_sftp_tab",
            Self::CloseTab => "shortcut_close_tab",
            Self::NextTab => "shortcut_next_tab",
            Self::PrevTab => "shortcut_prev_tab",
            Self::TerminalFind => "shortcut_terminal_find",
            Self::QuickOpen => "shortcut_quick_open",
            Self::Reconnect => "shortcut_reconnect",
        }
    }

    pub fn default_binding(self) -> &'static str {
        match self {
            Self::NewTerminalTab => "Ctrl+T",
            Self::NewSftpTab => "Ctrl+Shift+S",
            Self::CloseTab => "Ctrl+W",
            Self::NextTab => "Ctrl+Tab",
            Self::PrevTab => "Ctrl+Shift+Tab",
            Self::TerminalFind => "Ctrl+Shift+F",
            Self::QuickOpen => "Ctrl+P",
            Self::Reconnect => "Ctrl+Shift+R",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutBindings {
    pub new_terminal_tab: String,
    pub new_sftp_tab: String,
    pub close_tab: String,
    pub next_tab: String,
    pub prev_tab: String,
    pub terminal_find: String,
    pub quick_open: String,
    pub reconnect: String,
}

impl Default for ShortcutBindings {
    fn default() -> Self {
        Self {
            new_terminal_tab: ShortcutAction::NewTerminalTab.default_binding().to_owned(),
            new_sftp_tab: ShortcutAction::NewSftpTab.default_binding().to_owned(),
            close_tab: ShortcutAction::CloseTab.default_binding().to_owned(),
            next_tab: ShortcutAction::NextTab.default_binding().to_owned(),
            prev_tab: ShortcutAction::PrevTab.default_binding().to_owned(),
            terminal_find: ShortcutAction::TerminalFind.default_binding().to_owned(),
            quick_open: ShortcutAction::QuickOpen.default_binding().to_owned(),
            reconnect: ShortcutAction::Reconnect.default_binding().to_owned(),
        }
    }
}

impl ShortcutBindings {
    pub fn get(&self, action: ShortcutAction) -> &str {
        match action {
            ShortcutAction::NewTerminalTab => &self.new_terminal_tab,
            ShortcutAction::NewSftpTab => &self.new_sftp_tab,
            ShortcutAction::CloseTab => &self.close_tab,
            ShortcutAction::NextTab => &self.next_tab,
            ShortcutAction::PrevTab => &self.prev_tab,
            ShortcutAction::TerminalFind => &self.terminal_find,
            ShortcutAction::QuickOpen => &self.quick_open,
            ShortcutAction::Reconnect => &self.reconnect,
        }
    }

    pub fn set(&mut self, action: ShortcutAction, binding: String) {
        match action {
            ShortcutAction::NewTerminalTab => self.new_terminal_tab = binding,
            ShortcutAction::NewSftpTab => self.new_sftp_tab = binding,
            ShortcutAction::CloseTab => self.close_tab = binding,
            ShortcutAction::NextTab => self.next_tab = binding,
            ShortcutAction::PrevTab => self.prev_tab = binding,
            ShortcutAction::TerminalFind => self.terminal_find = binding,
            ShortcutAction::QuickOpen => self.quick_open = binding,
            ShortcutAction::Reconnect => self.reconnect = binding,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub terminal_theme: TerminalColorTheme,
    pub language: crate::i18n::Language,
    pub ui_font: String,
    pub ui_font_size: f32,
    pub terminal_font: String,
    pub terminal_zoom: f32,
    pub command_history_limit: usize,
    pub sidebar_collapsed: bool,
    pub console_collapsed: bool,
    pub auto_scroll: bool,
    pub session_logging: bool,
    pub session_log_retention_days: u32,
    pub auto_reconnect: bool,
    pub highlight_rules: Vec<HighlightRule>,
    pub split_ratio: f32,
    pub taskbar_progress: bool,
    pub taskbar_attention: bool,
    pub copy_on_select: bool,
    pub middle_click_paste: bool,
    pub transfer_conflict: crate::domain::TransferConflict,
    pub transfer_concurrency: usize,
    pub shortcuts: ShortcutBindings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            terminal_theme: TerminalColorTheme::RShellDark,
            language: crate::i18n::Language::detect(),
            ui_font: String::new(),
            ui_font_size: 14.0,
            terminal_font: String::new(),
            terminal_zoom: 1.0,
            command_history_limit: 500,
            sidebar_collapsed: false,
            console_collapsed: false,
            auto_scroll: true,
            session_logging: false,
            session_log_retention_days: 0,
            auto_reconnect: true,
            highlight_rules: Vec::new(),
            split_ratio: 0.5,
            taskbar_progress: true,
            taskbar_attention: true,
            copy_on_select: false,
            middle_click_paste: true,
            transfer_conflict: crate::domain::TransferConflict::Overwrite,
            transfer_concurrency: 3,
            shortcuts: ShortcutBindings::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RememberDuration {
    None,
    Week,
    Month,
    Forever,
}

impl RememberDuration {
    pub fn expiry(self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::None => None,
            Self::Week => Some(now + chrono::Duration::days(7)),
            Self::Month => Some(now + chrono::Duration::days(30)),
            Self::Forever => Some(now + chrono::Duration::days(365 * 100)),
        }
    }
}
