use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::domain::{
    AppSettings, HighlightRule, LogLevel, ShortcutAction, TerminalColorTheme, ThemeMode,
};
use crate::i18n::Language;

use super::ShellCoreApp;

#[derive(Serialize, Deserialize, Default)]
struct StoredHighlightRules {
    #[serde(default)]
    rules: Vec<StoredHighlightRule>,
}

#[derive(Serialize, Deserialize)]
struct StoredHighlightRule {
    keyword: String,
    color: String,
}

impl ShellCoreApp {
    pub fn persist_hosts(&mut self) {
        let (Some(storage), Some(cipher)) = (&mut self.storage, &self.cipher) else {
            return;
        };
        if let Err(error) = storage.save_host_tree(&self.hosts, cipher) {
            self.storage_error = Some(error.clone());
            self.log(LogLevel::Error, error);
        }
    }

    pub fn persist_settings(&mut self) {
        let Some(storage) = &mut self.storage else {
            return;
        };
        let values = settings_map(&self.settings);
        if let Err(error) = storage.save_settings(&values) {
            self.storage_error = Some(error);
        }
    }
}

pub(super) fn apply_settings_map(settings: &mut AppSettings, values: &HashMap<String, String>) {
    if let Some(value) = values.get("theme") {
        settings.theme = ThemeMode::parse(value);
    }
    if let Some(value) = values.get("terminal_theme") {
        settings.terminal_theme = TerminalColorTheme::parse(value);
    }
    if let Some(value) = values.get("language") {
        if let Some(language) = Language::parse(value) {
            settings.language = language;
        }
    }
    if let Some(value) = values.get("ui_font") {
        settings.ui_font = value.clone();
    }
    if let Some(value) = values.get("ui_font_size") {
        settings.ui_font_size = value.parse::<f32>().unwrap_or(14.0).clamp(
            crate::theme::UI_FONT_SIZE_MIN,
            crate::theme::UI_FONT_SIZE_MAX,
        );
    }
    if let Some(value) = values.get("terminal_font") {
        settings.terminal_font = value.clone();
    }
    if let Some(value) = values.get("terminal_zoom") {
        settings.terminal_zoom = value.parse::<f32>().unwrap_or(1.0).clamp(0.75, 1.6);
    }
    if let Some(value) = values.get("command_history_limit") {
        settings.command_history_limit = value.parse::<usize>().unwrap_or(500).clamp(10, 10_000);
    }
    if let Some(value) = values.get("sidebar_collapsed") {
        settings.sidebar_collapsed = value == "true";
    }
    if let Some(value) = values.get("console_collapsed") {
        settings.console_collapsed = value == "true";
    }
    if let Some(value) = values.get("auto_scroll") {
        settings.auto_scroll = value != "false";
    }
    if let Some(value) = values.get("session_logging") {
        settings.session_logging = value == "true";
    }
    if let Some(value) = values.get("session_log_retention_days") {
        settings.session_log_retention_days = value.parse::<u32>().unwrap_or(0).min(3650);
    }
    if let Some(value) = values.get("auto_reconnect") {
        settings.auto_reconnect = value != "false";
    }
    if let Some(value) = values.get("highlight_rules") {
        settings.highlight_rules = decode_highlight_rules(value);
    }
    if let Some(value) = values.get("split_ratio") {
        settings.split_ratio = value.parse::<f32>().unwrap_or(0.5).clamp(0.2, 0.8);
    }
    if let Some(value) = values.get("taskbar_progress") {
        settings.taskbar_progress = value != "false";
    }
    if let Some(value) = values.get("taskbar_attention") {
        settings.taskbar_attention = value != "false";
    }
    if let Some(value) = values.get("copy_on_select") {
        settings.copy_on_select = value == "true";
    }
    if let Some(value) = values.get("middle_click_paste") {
        settings.middle_click_paste = value != "false";
    }
    if let Some(value) = values.get("transfer_conflict") {
        settings.transfer_conflict = crate::domain::TransferConflict::parse(value);
    }
    if let Some(value) = values.get("transfer_concurrency") {
        settings.transfer_concurrency = value.parse::<usize>().unwrap_or(3).clamp(1, 5);
    }
    for action in ShortcutAction::ALL {
        if let Some(value) = values.get(&format!("shortcut.{}", action.key())) {
            settings.shortcuts.set(action, value.clone());
        }
    }
}

fn encode_highlight_rules(rules: &[HighlightRule]) -> String {
    let stored = StoredHighlightRules {
        rules: rules
            .iter()
            .map(|rule| StoredHighlightRule {
                keyword: rule.keyword.clone(),
                color: format!(
                    "#{:02x}{:02x}{:02x}",
                    rule.color[0], rule.color[1], rule.color[2]
                ),
            })
            .collect(),
    };
    toml::to_string(&stored).unwrap_or_default()
}

fn decode_highlight_rules(value: &str) -> Vec<HighlightRule> {
    let Ok(stored) = toml::from_str::<StoredHighlightRules>(value) else {
        return Vec::new();
    };
    stored
        .rules
        .into_iter()
        .filter_map(|rule| {
            let keyword = rule.keyword.trim().chars().take(100).collect::<String>();
            if keyword.is_empty() {
                return None;
            }
            let color = parse_hex_color(&rule.color)?;
            Some(HighlightRule { keyword, color })
        })
        .take(50)
        .collect()
}

fn parse_hex_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value.trim());
    if hex.len() != 6 {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ])
}

fn settings_map(settings: &AppSettings) -> HashMap<String, String> {
    let mut map = HashMap::from([
        ("theme".to_owned(), settings.theme.as_str().to_owned()),
        (
            "terminal_theme".to_owned(),
            settings.terminal_theme.as_str().to_owned(),
        ),
        ("language".to_owned(), settings.language.as_str().to_owned()),
        ("ui_font".to_owned(), settings.ui_font.clone()),
        (
            "ui_font_size".to_owned(),
            format!("{:.1}", settings.ui_font_size),
        ),
        ("terminal_font".to_owned(), settings.terminal_font.clone()),
        (
            "terminal_zoom".to_owned(),
            format!("{:.2}", settings.terminal_zoom),
        ),
        (
            "command_history_limit".to_owned(),
            settings.command_history_limit.to_string(),
        ),
        (
            "sidebar_collapsed".to_owned(),
            settings.sidebar_collapsed.to_string(),
        ),
        (
            "console_collapsed".to_owned(),
            settings.console_collapsed.to_string(),
        ),
        ("auto_scroll".to_owned(), settings.auto_scroll.to_string()),
        (
            "session_logging".to_owned(),
            settings.session_logging.to_string(),
        ),
        (
            "session_log_retention_days".to_owned(),
            settings.session_log_retention_days.to_string(),
        ),
        (
            "auto_reconnect".to_owned(),
            settings.auto_reconnect.to_string(),
        ),
        (
            "highlight_rules".to_owned(),
            encode_highlight_rules(&settings.highlight_rules),
        ),
        (
            "split_ratio".to_owned(),
            format!("{:.3}", settings.split_ratio),
        ),
        (
            "taskbar_progress".to_owned(),
            settings.taskbar_progress.to_string(),
        ),
        (
            "taskbar_attention".to_owned(),
            settings.taskbar_attention.to_string(),
        ),
        (
            "copy_on_select".to_owned(),
            settings.copy_on_select.to_string(),
        ),
        (
            "middle_click_paste".to_owned(),
            settings.middle_click_paste.to_string(),
        ),
        (
            "transfer_conflict".to_owned(),
            settings.transfer_conflict.as_str().to_owned(),
        ),
        (
            "transfer_concurrency".to_owned(),
            settings.transfer_concurrency.clamp(1, 5).to_string(),
        ),
    ]);
    for action in ShortcutAction::ALL {
        map.insert(
            format!("shortcut.{}", action.key()),
            settings.shortcuts.get(action).to_owned(),
        );
    }
    map
}

#[cfg(test)]
mod tests {
    use super::{apply_settings_map, settings_map};
    use crate::domain::AppSettings;
    use std::collections::HashMap;

    #[test]
    fn highlight_rules_round_trip() {
        let settings = AppSettings {
            highlight_rules: vec![crate::domain::HighlightRule {
                keyword: "ERROR".to_owned(),
                color: [255, 85, 85],
            }],
            ..AppSettings::default()
        };

        let map = settings_map(&settings);
        let mut loaded = AppSettings::default();
        apply_settings_map(&mut loaded, &map);

        assert_eq!(loaded.highlight_rules, settings.highlight_rules);
    }

    #[test]
    fn shortcuts_round_trip() {
        let mut settings = AppSettings::default();
        settings.shortcuts.set(
            crate::domain::ShortcutAction::CloseTab,
            "Ctrl+Shift+X".to_owned(),
        );
        settings
            .shortcuts
            .set(crate::domain::ShortcutAction::NextTab, String::new());

        let map = settings_map(&settings);
        let mut loaded = AppSettings::default();
        apply_settings_map(&mut loaded, &map);

        assert_eq!(loaded.shortcuts, settings.shortcuts);
        assert!(loaded
            .shortcuts
            .get(crate::domain::ShortcutAction::NextTab)
            .is_empty());
    }

    #[test]
    fn ui_font_size_round_trips_and_clamps() {
        let mut settings = AppSettings::default();
        apply_settings_map(
            &mut settings,
            &HashMap::from([("ui_font_size".to_owned(), "16.5".to_owned())]),
        );
        assert_eq!(settings.ui_font_size, 16.5);
        assert_eq!(
            settings_map(&settings).get("ui_font_size"),
            Some(&"16.5".to_owned())
        );

        apply_settings_map(
            &mut settings,
            &HashMap::from([
                ("ui_font_size".to_owned(), "99".to_owned()),
                ("command_history_limit".to_owned(), "99999".to_owned()),
            ]),
        );
        assert_eq!(settings.ui_font_size, crate::theme::UI_FONT_SIZE_MAX);
        assert_eq!(settings.command_history_limit, 10_000);

        apply_settings_map(
            &mut settings,
            &HashMap::from([("ui_font_size".to_owned(), "1".to_owned())]),
        );
        assert_eq!(settings.ui_font_size, crate::theme::UI_FONT_SIZE_MIN);
        assert_eq!(
            settings_map(&settings).get("command_history_limit"),
            Some(&"10000".to_owned())
        );
    }

    #[test]
    fn transfer_concurrency_is_persisted_and_limited_to_five() {
        let mut settings = AppSettings::default();
        apply_settings_map(
            &mut settings,
            &HashMap::from([("transfer_concurrency".to_owned(), "99".to_owned())]),
        );
        assert_eq!(settings.transfer_concurrency, 5);
        assert_eq!(
            settings_map(&settings).get("transfer_concurrency"),
            Some(&"5".to_owned())
        );

        apply_settings_map(
            &mut settings,
            &HashMap::from([("transfer_concurrency".to_owned(), "0".to_owned())]),
        );
        assert_eq!(settings.transfer_concurrency, 1);
    }
}
