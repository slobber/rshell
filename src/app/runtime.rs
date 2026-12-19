use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers, ViewportCommand};

use crate::domain::{Axis, ShortcutAction, TransferStatus};

use super::shortcuts::parse_binding;
use super::ShellCoreApp;

impl ShellCoreApp {
    pub(super) fn tick(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.last_tick = now;
        let rdp_active = self
            .workspace
            .active_tab()
            .is_some_and(|tab| tab.kind == crate::domain::TabKind::Rdp);
        if !rdp_active {
            crate::rdp::keyboard_capture::set_enabled(false);
        }
        self.poll_ssh_events(ctx);
        self.pump_transfer_queue();
        self.poll_rdp_events(ctx);
        self.process_reconnects();
        self.process_startup_commands();
        self.process_sftp_follow();

        if self
            .toast
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(3))
        {
            self.toast = None;
        }

        let active_transfers = self
            .transfers
            .iter()
            .any(|transfer| transfer.status == TransferStatus::Active);
        ctx.request_repaint_after(if active_transfers || self.rdp.has_sessions() {
            Duration::from_millis(80)
        } else {
            Duration::from_millis(500)
        });
    }

    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.shortcut_capture.is_some() {
            return;
        }
        if self.rdp_fullscreen_tab.is_some()
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.exit_rdp_fullscreen(ctx);
            return;
        }
        if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::F11)) {
            if self.rdp_fullscreen_tab.is_some() {
                self.exit_rdp_fullscreen(ctx);
            } else if let Some(tab_id) = self
                .workspace
                .active_tab()
                .filter(|tab| tab.kind == crate::domain::TabKind::Rdp)
                .map(|tab| tab.id)
            {
                self.enter_rdp_fullscreen(tab_id, ctx);
            }
            return;
        }
        let dialog_open = self.settings_open
            || self.tunnel_dialog_open
            || self.keyring_open
            || self.snippets_open
            || self.about_open
            || self.command_palette_open
            || self.session_logs_open
            || self.host_dialog.is_some()
            || self.folder_dialog.is_some()
            || self.folder_delete.is_some()
            || self.host_delete.is_some()
            || self.command_history.is_some()
            || self.editor_dialog.is_some()
            || self.chmod_dialog.is_some()
            || self.hash_dialog.is_some()
            || self.sftp_file_dialog.is_some();
        let search_open = self.workspace.active_tab().is_some_and(|tab| {
            tab.kind == crate::domain::TabKind::Terminal && tab.terminal_search.open
        });
        if !dialog_open
            && search_open
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            let mut focus = None;
            if let Some(tab) = self.workspace.active_tab_mut() {
                tab.terminal_search.open = false;
                focus = Some(tab.id);
            }
            if let Some(tab_id) = focus {
                self.pending_focus_tab = Some(tab_id);
            }
            return;
        }
        if (self.tree_rename.is_some() || dialog_open)
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            if self.tree_rename.take().is_some() {
                return;
            }
            self.settings_open = false;
            self.tunnel_dialog_open = false;
            self.keyring_open = false;
            self.snippets_open = false;
            self.about_open = false;
            self.command_palette_open = false;
            self.session_logs_open = false;
            self.session_log_clear_confirm = false;
            self.host_dialog = None;
            self.folder_dialog = None;
            self.folder_delete = None;
            self.host_delete = None;
            self.command_history = None;
            self.editor_dialog = None;
            self.chmod_dialog = None;
            self.hash_dialog = None;
            self.sftp_file_dialog = None;
            return;
        }
        if !dialog_open && self.tree_rename.is_none() {
            let text_focus = ctx.text_edit_focused();
            if let Some(action) = self.take_shortcut(ctx) {
                let text_editing_action = matches!(
                    action,
                    ShortcutAction::QuickOpen
                        | ShortcutAction::TerminalFind
                        | ShortcutAction::NextTab
                        | ShortcutAction::PrevTab
                );
                if !text_focus || text_editing_action {
                    self.run_shortcut(action);
                    return;
                }
            }
            if search_open {
                let step = if ctx.input_mut(|input| {
                    input.consume_key(
                        Modifiers {
                            shift: true,
                            ..Default::default()
                        },
                        Key::F3,
                    )
                }) {
                    Some(false)
                } else if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::F3)) {
                    Some(true)
                } else {
                    None
                };
                if let Some(forward) = step {
                    if let Some(tab) = self.workspace.active_tab_mut() {
                        if tab.kind == crate::domain::TabKind::Terminal {
                            tab.search_step(forward);
                        }
                    }
                }
            }
            for (index, key) in [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ]
            .into_iter()
            .enumerate()
            {
                if ctx.input_mut(|input| input.consume_key(Modifiers::ALT, key)) {
                    self.activate_focused_tab(index);
                    break;
                }
            }
        }
        // Escape is left in the event stream when no dialog is open so the
        // terminal and RDP surfaces can forward it to the remote session.
        if ctx.text_edit_focused() {
            return;
        }
        let command = Modifiers::COMMAND;
        let shifted = Modifiers {
            command: true,
            shift: true,
            ..Default::default()
        };
        if ctx.input_mut(|input| input.consume_key(command, Key::N)) {
            self.open_new_session();
        } else if ctx.input_mut(|input| input.consume_key(command, Key::B)) {
            self.broadcast = !self.broadcast;
        } else if ctx.input_mut(|input| input.consume_key(command, Key::D)) {
            self.split_active(Axis::Horizontal);
        } else if ctx.input_mut(|input| input.consume_key(shifted, Key::D)) {
            self.split_active(Axis::Vertical);
        } else if ctx.input_mut(|input| input.consume_key(command, Key::Comma)) {
            self.settings_open = true;
        } else if ctx.input_mut(|input| input.consume_key(command, Key::Backtick)) {
            self.settings.console_collapsed = !self.settings.console_collapsed;
            self.persist_settings();
        } else if ctx.input_mut(|input| input.consume_key(shifted, Key::L)) {
            self.toggle_theme(ctx);
        } else if ctx.input_mut(|input| input.consume_key(command, Key::Q)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if ctx.input_mut(|input| input.consume_key(command, Key::Plus)) {
            self.settings.terminal_zoom = (self.settings.terminal_zoom + 0.1).min(1.6);
            self.persist_settings();
        } else if ctx.input_mut(|input| input.consume_key(command, Key::Minus)) {
            self.settings.terminal_zoom = (self.settings.terminal_zoom - 0.1).max(0.75);
            self.persist_settings();
        }
    }

    fn take_shortcut(&self, ctx: &egui::Context) -> Option<ShortcutAction> {
        let mut candidates = ShortcutAction::ALL
            .iter()
            .filter_map(|action| {
                let (modifiers, key) = parse_binding(self.settings.shortcuts.get(*action))?;
                let weight = u8::from(modifiers.command || modifiers.ctrl)
                    + u8::from(modifiers.shift)
                    + u8::from(modifiers.alt);
                Some((weight, *action, modifiers, key))
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|(weight, ..)| std::cmp::Reverse(*weight));
        candidates
            .into_iter()
            .find_map(|(_, action, modifiers, key)| {
                ctx.input_mut(|input| input.consume_key(modifiers, key))
                    .then_some(action)
            })
    }

    fn run_shortcut(&mut self, action: ShortcutAction) {
        match action {
            ShortcutAction::NewTerminalTab => self.new_terminal_tab(),
            ShortcutAction::NewSftpTab => self.new_sftp_tab(),
            ShortcutAction::CloseTab => self.close_focused_tab(),
            ShortcutAction::NextTab => self.cycle_focused_tab(1),
            ShortcutAction::PrevTab => self.cycle_focused_tab(-1),
            ShortcutAction::TerminalFind => self.toggle_terminal_search(),
            ShortcutAction::QuickOpen => {
                self.command_palette_open = true;
                self.command_palette_query.clear();
            }
            ShortcutAction::Reconnect => self.reconnect_active(),
        }
    }

    fn toggle_terminal_search(&mut self) {
        let mut focus = None;
        if let Some(tab) = self.workspace.active_tab_mut() {
            if tab.kind == crate::domain::TabKind::Terminal {
                let open = !tab.terminal_search.open;
                tab.terminal_search.open = open;
                tab.terminal_search.focus_pending = open;
                tab.terminal_search.last_checked = -1.0;
                tab.scroll_to_bottom = false;
                if !open {
                    focus = Some(tab.id);
                }
            }
        }
        if let Some(tab_id) = focus {
            self.pending_focus_tab = Some(tab_id);
        }
    }
}
