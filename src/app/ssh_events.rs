use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportCommand};

use crate::domain::{
    find_host, find_host_mut, ConnectionBackend, HostStatus, LogLevel, TabKind,
    TransferDestination, TransferStatus,
};
use crate::ssh::SshEvent;

use super::{BastionStatus, LatencySample, ShellCoreApp};

impl ShellCoreApp {
    fn tab_startup_script(&mut self, tab_id: u64, host_id: u64) -> String {
        let mut startup_command = find_host(&self.hosts, host_id)
            .map(|host| session_script(&host.env_vars, &host.startup_command))
            .unwrap_or_default();
        let pending_cd = self
            .workspace
            .find_tab_mut(tab_id)
            .filter(|tab| tab.kind == TabKind::Terminal)
            .and_then(|tab| tab.pending_cd.take());
        if let Some(cwd) = pending_cd {
            if !startup_command.trim().is_empty() {
                startup_command.push('\n');
            }
            startup_command.push_str(&cd_command(&cwd));
        }
        startup_command
    }

    pub(super) fn poll_ssh_events(&mut self, ctx: &egui::Context) {
        let events = self.ssh.drain_events();
        if events.is_empty() {
            return;
        }

        for event in events {
            match event {
                SshEvent::HostKey {
                    host_key,
                    fingerprint,
                    trusted,
                    mismatch,
                    ..
                } => {
                    if mismatch {
                        self.log(
                            LogLevel::Error,
                            format!(
                                "SSH host key mismatch for {host_key}; connection rejected ({fingerprint})."
                            ),
                        );
                    } else if !trusted {
                        if let Some(storage) = &mut self.storage {
                            if let Err(error) = storage.save_known_host_key(&host_key, &fingerprint)
                            {
                                self.log(LogLevel::Error, error);
                            }
                        }
                        self.ssh
                            .trust_host_key(host_key.clone(), fingerprint.clone());
                        self.log(
                            LogLevel::Warning,
                            format!("Trusted new SSH host key for {host_key}: {fingerprint}"),
                        );
                    } else {
                        self.log(
                            LogLevel::Info,
                            format!("SSH host key verified for {host_key}: {fingerprint}"),
                        );
                    }
                }
                SshEvent::Connected {
                    tab_id,
                    host_id,
                    latency_ms,
                    ..
                } => {
                    self.connected_hosts.insert(host_id);
                    self.latency_samples.insert(
                        host_id,
                        LatencySample {
                            last_ms: latency_ms,
                            jitter_ms: 0,
                        },
                    );
                    if self
                        .workspace
                        .find_tab(tab_id)
                        .is_some_and(|tab| tab.kind == TabKind::Terminal)
                    {
                        self.pending_reconnects.remove(&host_id);
                        self.reconnect_attempts.remove(&host_id);
                        self.manual_disconnects.remove(&host_id);
                    }
                    let host_info = self
                        .hosts
                        .iter()
                        .flat_map(flatten_visible_hosts)
                        .find(|host| host.id == host_id)
                        .map(|host| (host.address(), host.backend));
                    let address = host_info
                        .as_ref()
                        .map(|(address, _)| address.clone())
                        .unwrap_or_else(|| format!("host #{host_id}"));
                    let via_bastion = find_host(&self.hosts, host_id)
                        .is_some_and(|host| host.via_bastion());
                    if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                        host.status = if via_bastion {
                            HostStatus::Connecting
                        } else {
                            HostStatus::Online
                        };
                        host.latency_ms = Some(latency_ms);
                    }
                    if !via_bastion {
                        let startup_command = self.tab_startup_script(tab_id, host_id);
                        if !startup_command.trim().is_empty()
                            && self
                                .workspace
                                .find_tab(tab_id)
                                .is_some_and(|tab| tab.kind == TabKind::Terminal)
                        {
                            self.pending_startup_commands.insert(
                                tab_id,
                                (Instant::now() + Duration::from_millis(800), startup_command),
                            );
                        }
                    }
                    let message = match host_info.map(|(_, backend)| backend) {
                        Some(ConnectionBackend::LocalWsl) => {
                            format!("WSL shell started: {address} in {latency_ms} ms.")
                        }
                        _ => format!("SSH authenticated to {address} in {latency_ms} ms."),
                    };
                    self.log(LogLevel::Success, message);
                    if !via_bastion {
                        self.start_auto_tunnels(host_id);
                    }
                }
                SshEvent::BastionState {
                    tab_id,
                    phase,
                    reason,
                    paused,
                } => {
                    self.bastion_status.insert(
                        tab_id,
                        BastionStatus {
                            phase,
                            reason: reason.clone(),
                            paused,
                        },
                    );
                    if paused {
                        if let Some(reason) = reason {
                            self.log(LogLevel::Warning, format!("Bastion: {reason}"));
                        }
                    }
                }
                SshEvent::SessionReady { tab_id, host_id } => {
                    if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                        host.status = HostStatus::Online;
                    }
                    self.bastion_status.remove(&tab_id);
                    let startup_command = self.tab_startup_script(tab_id, host_id);
                    if !startup_command.trim().is_empty()
                        && self
                            .workspace
                            .find_tab(tab_id)
                            .is_some_and(|tab| tab.kind == TabKind::Terminal)
                    {
                        self.pending_startup_commands.insert(
                            tab_id,
                            (Instant::now() + Duration::from_millis(800), startup_command),
                        );
                    }
                    let name = find_host(&self.hosts, host_id)
                        .map(|host| host.name.clone())
                        .unwrap_or_else(|| format!("host #{host_id}"));
                    self.log(
                        LogLevel::Success,
                        format!("Bastion session ready: {name}."),
                    );
                }
                SshEvent::Latency {
                    host_id,
                    latency_ms,
                } => {
                    let sample = self.latency_samples.entry(host_id).or_insert(LatencySample {
                        last_ms: latency_ms,
                        jitter_ms: 0,
                    });
                    let previous_jitter = sample.jitter_ms;
                    let jitter_ms = update_latency_sample(sample, latency_ms);
                    if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                        host.latency_ms = Some(latency_ms);
                    }
                    if jitter_ms > JITTER_WARN_MS && previous_jitter <= JITTER_WARN_MS {
                        let name = find_host(&self.hosts, host_id)
                            .map(|host| host.name.clone())
                            .unwrap_or_else(|| format!("host #{host_id}"));
                        self.log(
                            LogLevel::Warning,
                            format!("Network jitter on {name}: ±{jitter_ms} ms."),
                        );
                    }
                }
                SshEvent::ConnectFailed {
                    tab_id,
                    host_id,
                    message,
                } => {
                    let was_reconnecting = self.reconnect_attempts.contains_key(&host_id);
                    self.ssh.forget_session(tab_id);
                    if let Some((tab, left)) = self.workspace.find_tab_for_sftp_session_mut(tab_id)
                    {
                        if left {
                            tab.left_loading = false;
                            tab.left_session_id = None;
                            tab.local_error = Some(message.clone());
                        }
                    }
                    let other_sessions = self.ssh.session_count_for_host(host_id) > 0;
                    if !other_sessions {
                        self.connected_hosts.remove(&host_id);
                        self.latency_samples.remove(&host_id);
                    }
                    let address = self
                        .hosts
                        .iter()
                        .flat_map(flatten_visible_hosts)
                        .find(|host| host.id == host_id)
                        .map(|host| host.address())
                        .unwrap_or_else(|| format!("host #{host_id}"));
                    if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                        host.status = if other_sessions {
                            HostStatus::Online
                        } else {
                            HostStatus::Error
                        };
                        host.latency_ms = None;
                    }
                    self.log(
                        LogLevel::Error,
                        format!("Connection to {address} failed: {message}"),
                    );
                    if let Some(tab) = self.workspace.find_tab_mut(tab_id) {
                        if tab.kind == TabKind::Terminal {
                            tab.terminal
                                .write_text(&format!("\r\nConnection failed: {message}\r\n"));
                        }
                    }
                    self.toast(format!("SSH connection failed: {message}"));
                    if was_reconnecting
                        && self
                            .workspace
                            .find_tab(tab_id)
                            .is_some_and(|tab| tab.kind == TabKind::Terminal)
                    {
                        self.schedule_reconnect(host_id);
                    }
                }
                SshEvent::OsDetected { host_id, os } => {
                    if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                        if host.os != os {
                            host.os = os;
                            self.persist_hosts();
                        }
                    }
                }
                SshEvent::TerminalData { tab_id, data } => {
                    let mut cursor_report = None;
                    if let Some(tab) = self.workspace.find_tab_mut(tab_id) {
                        if tab.kind == TabKind::Terminal {
                            tab.terminal.process(&data);
                            if self.settings.session_logging {
                                self.session_log.data(tab_id, &data);
                            }
                            tab.scroll_to_bottom = !tab.terminal_search.open;
                            if requests_cursor_position(&data) {
                                let (row, col) = tab
                                    .terminal
                                    .with_screen(|screen| screen.cursor_position())
                                    .unwrap_or((0, 0));
                                cursor_report =
                                    Some(format!("\x1b[{};{}R", row + 1, col + 1).into_bytes());
                            }
                        }
                    }
                    if let Some(report) = cursor_report {
                        self.ssh.send_input(tab_id, report);
                    }
                }
                SshEvent::TerminalClosed {
                    tab_id,
                    host_id,
                    message,
                } => {
                    let session_was_active = self.ssh.has_session(tab_id);
                    self.ssh.forget_session(tab_id);
                    self.bastion_status.remove(&tab_id);
                    self.tunnels.retain(|tunnel| tunnel.tab_id != tab_id);
                    if session_was_active {
                        if let Some(tab) = self.workspace.find_tab_mut(tab_id) {
                            tab.terminal
                                .write_text(&format!("\r\n\x1b[33m[SSH] {message}\x1b[0m\r\n"));
                        }
                    }
                    let name = self
                        .hosts
                        .iter()
                        .flat_map(flatten_visible_hosts)
                        .find(|host| host.id == host_id)
                        .map(|host| host.name.clone())
                        .unwrap_or_else(|| format!("host #{host_id}"));
                    self.log(LogLevel::Warning, format!("{name}: {message}"));
                    let other_sessions = self.ssh.session_count_for_host(host_id) > 0;
                    if !other_sessions {
                        self.connected_hosts.remove(&host_id);
                        self.latency_samples.remove(&host_id);
                        if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                            host.status = HostStatus::Offline;
                            host.latency_ms = None;
                        }
                    }
                    let clean_exit = message.contains("exited with status")
                        || message.contains("terminated by signal");
                    let is_ssh = find_host(&self.hosts, host_id)
                        .is_some_and(|host| host.backend == ConnectionBackend::Ssh);
                    let reconnecting = self.reconnect_attempts.contains_key(&host_id)
                        || self.pending_reconnects.contains_key(&host_id);
                    let tab_exists = self
                        .workspace
                        .find_tab(tab_id)
                        .is_some_and(|tab| tab.kind == TabKind::Terminal);
                    if session_was_active && is_ssh && !clean_exit && !reconnecting && tab_exists {
                        self.schedule_reconnect(host_id);
                    }
                }
                SshEvent::SftpHome { tab_id, path } => {
                    if let Some((tab, left)) = self.workspace.find_tab_for_sftp_session_mut(tab_id)
                    {
                        if left {
                            tab.local_cwd = path.clone();
                            tab.local_path_input = path.clone();
                            tab.left_request_path = path;
                            tab.left_loading = true;
                        } else {
                            tab.remote_cwd = path.clone();
                            tab.remote_path_input = path.clone();
                            tab.remote_request_path = path;
                            tab.remote_loading = true;
                            tab.followed_cwd.clear();
                        }
                    }
                }
                SshEvent::RemoteEntries {
                    tab_id,
                    path,
                    mut entries,
                } => {
                    entries.sort_by(|left, right| {
                        right
                            .is_dir
                            .cmp(&left.is_dir)
                            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                    });
                    if let Some((tab, left)) = self.workspace.find_tab_for_sftp_session_mut(tab_id)
                    {
                        if left {
                            tab.local_cwd = path.clone();
                            tab.local_path_input = path;
                            tab.local_entries = entries;
                            tab.left_loading = false;
                            tab.local_error = None;
                            tab.local_selected.clear();
                            tab.local_anchor = None;
                        } else {
                            tab.remote_cwd = path.clone();
                            tab.remote_path_input = path;
                            tab.remote_entries = entries;
                            tab.remote_loading = false;
                            tab.remote_error = None;
                            tab.remote_selected.clear();
                            tab.remote_anchor = None;
                        }
                    }
                }
                SshEvent::RemoteError {
                    tab_id,
                    path,
                    message,
                } => {
                    if let Some((tab, left)) = self.workspace.find_tab_for_sftp_session_mut(tab_id)
                    {
                        if left {
                            tab.left_loading = false;
                            tab.local_error = Some(message.clone());
                            tab.left_request_path = path;
                        } else {
                            tab.remote_loading = false;
                            tab.remote_error = Some(message.clone());
                            tab.remote_request_path = path;
                        }
                    }
                    self.log(LogLevel::Error, message);
                }
                SshEvent::SftpChanged {
                    tab_id,
                    directory,
                    message,
                } => {
                    let mut refresh = None;
                    if let Some((tab, left)) = self.workspace.find_tab_for_sftp_session_mut(tab_id)
                    {
                        if left {
                            if let Some(session_id) = tab.left_session_id {
                                tab.left_loading = true;
                                tab.local_error = None;
                                tab.left_request_path = directory.clone();
                                tab.local_selected.clear();
                                tab.local_anchor = None;
                                refresh = Some((session_id, directory));
                            }
                        } else {
                            tab.remote_loading = true;
                            tab.remote_error = None;
                            tab.remote_request_path = directory.clone();
                            tab.remote_selected.clear();
                            tab.remote_anchor = None;
                            refresh = Some((tab.id, directory));
                        }
                    }
                    self.log(LogLevel::Success, message.clone());
                    self.toast(message);
                    if let Some((session_id, path)) = refresh {
                        self.ssh.list_remote(session_id, path);
                    }
                }
                SshEvent::FileContent {
                    tab_id,
                    path,
                    content,
                    truncated,
                } => {
                    if let Some(dialog) = &mut self.editor_dialog {
                        if dialog.tab_id == Some(tab_id) && dialog.path == path {
                            dialog.content = content;
                            dialog.truncated = truncated;
                        }
                    }
                }
                SshEvent::FileSaved { path, .. } => {
                    self.log(LogLevel::Success, format!("Saved remote file {path}."));
                    self.toast(self.t("saved"));
                }
                SshEvent::PermissionsChanged { tab_id, path, mode } => {
                    self.log(LogLevel::Success, format!("chmod {mode} applied to {path}"));
                    let mut refresh = None;
                    if let Some((tab, left)) = self.workspace.find_tab_for_sftp_session_mut(tab_id)
                    {
                        refresh = Some(if left {
                            tab.local_cwd.clone()
                        } else {
                            tab.remote_cwd.clone()
                        });
                    }
                    if let Some(path) = refresh {
                        self.ssh.list_remote(tab_id, path);
                    }
                }
                SshEvent::HashResult { path, hashes, .. } => {
                    if let Some(dialog) = &mut self.hash_dialog {
                        if dialog.path == path {
                            dialog.hashes = Some(hashes);
                        }
                    }
                }
                SshEvent::TransferProgress {
                    transfer_id,
                    transferred_bytes,
                    total_bytes,
                    speed_bps,
                } => {
                    if let Some(transfer) = self
                        .transfers
                        .iter_mut()
                        .find(|transfer| transfer.id == transfer_id)
                    {
                        if transfer.status != TransferStatus::Paused {
                            transfer.status = TransferStatus::Active;
                            transfer.transferred_bytes = transferred_bytes;
                            transfer.total_bytes = total_bytes.max(1.0);
                            transfer.speed_bps = speed_bps;
                        }
                    }
                }
                SshEvent::TransferDone {
                    transfer_id,
                    total_bytes,
                } => {
                    let mut completed = None;
                    let mut refresh = None;
                    if let Some(transfer) = self
                        .transfers
                        .iter_mut()
                        .find(|transfer| transfer.id == transfer_id)
                    {
                        transfer.status = TransferStatus::Done;
                        transfer.transferred_bytes = total_bytes.max(transfer.transferred_bytes);
                        transfer.total_bytes = total_bytes.max(1.0);
                        transfer.speed_bps = 0.0;
                        transfer.logged_done = true;
                        completed = Some(transfer.name.clone());
                        refresh = Some((transfer.tab_id, transfer.destination_side));
                    }
                    self.ssh.finish_transfer(transfer_id);
                    if let Some(name) = completed {
                        self.log(LogLevel::Success, format!("[SFTP] '{name}' completed."));
                        if self.settings.taskbar_attention {
                            ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                                egui::UserAttentionType::Informational,
                            ));
                        }
                    }
                    if let Some((tab_id, destination)) = refresh {
                        match destination {
                            TransferDestination::Local => {
                                if let Some(tab) = self.workspace.find_tab_mut(tab_id) {
                                    crate::app::sessions::refresh_local_directory(tab);
                                }
                            }
                            TransferDestination::LeftRemote => {
                                let request = self.workspace.find_tab_mut(tab_id).and_then(|tab| {
                                    tab.left_session_id.map(|session_id| {
                                        tab.left_loading = true;
                                        tab.local_error = None;
                                        (session_id, tab.local_cwd.clone())
                                    })
                                });
                                if let Some((session_id, path)) = request {
                                    self.ssh.list_remote(session_id, path);
                                }
                            }
                            TransferDestination::RightRemote => {
                                let request = self.workspace.find_tab_mut(tab_id).map(|tab| {
                                    tab.remote_loading = true;
                                    tab.remote_error = None;
                                    (tab.id, tab.remote_cwd.clone())
                                });
                                if let Some((session_id, path)) = request {
                                    self.ssh.list_remote(session_id, path);
                                }
                            }
                        }
                    }
                    self.pump_transfer_queue();
                }
                SshEvent::TransferFailed {
                    transfer_id,
                    message,
                } => {
                    let mut failed_name = None;
                    if let Some(transfer) = self
                        .transfers
                        .iter_mut()
                        .find(|transfer| transfer.id == transfer_id)
                    {
                        transfer.status = TransferStatus::Failed;
                        transfer.speed_bps = 0.0;
                        failed_name = Some(transfer.name.clone());
                    }
                    if let Some(name) = failed_name {
                        self.log(LogLevel::Error, format!("[SFTP] {name} failed: {message}"));
                    } else {
                        self.log(LogLevel::Error, message);
                    }
                    self.ssh.finish_transfer(transfer_id);
                    self.pump_transfer_queue();
                }
                SshEvent::TransferSkipped {
                    transfer_id,
                    message,
                } => {
                    if let Some(transfer) = self
                        .transfers
                        .iter_mut()
                        .find(|transfer| transfer.id == transfer_id)
                    {
                        transfer.status = TransferStatus::Skipped;
                        transfer.speed_bps = 0.0;
                    }
                    self.log(LogLevel::Warning, message);
                    self.ssh.finish_transfer(transfer_id);
                    self.pump_transfer_queue();
                }
                SshEvent::TransferRenamed {
                    transfer_id,
                    destination,
                } => {
                    if let Some(transfer) = self
                        .transfers
                        .iter_mut()
                        .find(|transfer| transfer.id == transfer_id)
                    {
                        transfer.destination = destination.clone();
                    }
                    self.log(
                        LogLevel::Transfer,
                        format!("[SFTP] Destination renamed to {destination}"),
                    );
                }
                SshEvent::TransferCancelled { transfer_id } => {
                    self.ssh.finish_transfer(transfer_id);
                    self.pump_transfer_queue();
                }
                SshEvent::ClipboardFilesReady { request_id, paths } => {
                    if self.pending_clipboard_copy == Some(request_id) {
                        self.pending_clipboard_copy = None;
                        if !crate::ui::clipboard::copy_files_to_clipboard(&paths) {
                            self.toast(self.t("clipboard_copy_failed"));
                        } else {
                            self.toast(self.t("files_copied"));
                        }
                    }
                }
                SshEvent::ClipboardFilesFailed {
                    request_id,
                    message,
                } => {
                    if self.pending_clipboard_copy == Some(request_id) {
                        self.pending_clipboard_copy = None;
                        self.log(LogLevel::Error, message);
                        self.toast(self.t("clipboard_copy_failed"));
                    }
                }
                SshEvent::TunnelStarted { tunnel_id, local } => {
                    if let Some(tunnel) = self
                        .tunnels
                        .iter_mut()
                        .find(|tunnel| tunnel.id == tunnel_id)
                    {
                        tunnel.state = crate::domain::TunnelState::Online;
                        tunnel.local = local.clone();
                    }
                    self.log(LogLevel::Success, format!("Tunnel listening on {local}."));
                    self.toast(format!("{}: {local}", self.t("tunnel_started")));
                }
                SshEvent::TunnelFailed { tunnel_id, message } => {
                    if let Some(tunnel) = self
                        .tunnels
                        .iter_mut()
                        .find(|tunnel| tunnel.id == tunnel_id)
                    {
                        tunnel.state = crate::domain::TunnelState::Error;
                    }
                    self.log(LogLevel::Error, format!("Tunnel failed: {message}"));
                    self.toast(format!("{}: {message}", self.t("tunnel_failed")));
                }
                SshEvent::TunnelStopped { tunnel_id } => {
                    self.tunnels.retain(|tunnel| tunnel.id != tunnel_id);
                    self.log(LogLevel::Info, format!("Tunnel #{tunnel_id} stopped."));
                }
                SshEvent::Notice { level, message, .. } => self.log(level, message),
            }
        }
        ctx.request_repaint();
    }
}

fn flatten_visible_hosts(folder: &crate::domain::HostFolder) -> Vec<&crate::domain::Host> {
    let mut hosts = folder.hosts.iter().collect::<Vec<_>>();
    for child in &folder.children {
        hosts.extend(flatten_visible_hosts(child));
    }
    hosts
}

fn requests_cursor_position(data: &[u8]) -> bool {
    data.windows(4).any(|window| window == b"\x1b[6n")
}

const JITTER_WARN_MS: u32 = 80;

fn update_latency_sample(sample: &mut LatencySample, latency_ms: u32) -> u32 {
    let delta = sample.last_ms.abs_diff(latency_ms);
    let jitter = (sample.jitter_ms.saturating_mul(3) + delta) / 4;
    sample.last_ms = latency_ms;
    sample.jitter_ms = jitter;
    jitter
}

fn cd_command(cwd: &str) -> String {
    if cwd == "~" {
        return "cd ~".to_owned();
    }
    match cwd.strip_prefix("~/") {
        Some(rest) => format!("cd -- ~/{}", shell_quote(rest)),
        None => format!("cd -- {}", shell_quote(cwd)),
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn session_script(env_vars: &str, startup_command: &str) -> String {
    let mut lines = env_exports(env_vars);
    let startup = startup_command.trim();
    if !startup.is_empty() {
        lines.push(startup.to_owned());
    }
    lines.join("\n")
}

fn env_exports(env_vars: &str) -> Vec<String> {
    env_vars
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if !is_env_name(key) {
                return None;
            }
            Some(format!("export {}={}", key, shell_quote(value.trim())))
        })
        .collect()
}

fn is_env_name(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::{
        cd_command, env_exports, session_script, shell_quote, update_latency_sample, LatencySample,
    };

    #[test]
    fn cd_commands_preserve_paths_with_spaces_and_quotes() {
        assert_eq!(cd_command("/srv/app"), "cd -- '/srv/app'");
        assert_eq!(cd_command("~/my dir"), "cd -- ~/'my dir'");
        assert_eq!(cd_command("/tmp/it's"), "cd -- '/tmp/it'\\''s'");
        assert_eq!(cd_command("~"), "cd ~");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn latency_jitter_is_smoothed_across_samples() {
        let mut sample = LatencySample {
            last_ms: 40,
            jitter_ms: 0,
        };
        assert_eq!(update_latency_sample(&mut sample, 40), 0);
        assert_eq!(update_latency_sample(&mut sample, 80), 10);
        assert_eq!(update_latency_sample(&mut sample, 40), 17);
        assert_eq!(sample.last_ms, 40);
        assert_eq!(sample.jitter_ms, 17);
    }

    #[test]
    fn env_exports_quote_values_and_skip_invalid_lines() {
        let exports = env_exports(
            "LANG=C.UTF-8\n# comment\n\nBAD-KEY=x\nNO_EQUALS\nGREETING=hi there\nTOKEN=it's",
        );
        assert_eq!(
            exports,
            vec![
                "export LANG='C.UTF-8'",
                "export GREETING='hi there'",
                "export TOKEN='it'\\''s'",
            ]
        );
    }

    #[test]
    fn session_script_puts_exports_before_startup_command() {
        assert_eq!(
            session_script("A=1", "  cd /srv && tmux attach  "),
            "export A='1'\ncd /srv && tmux attach"
        );
        assert_eq!(session_script("", " echo hi "), "echo hi");
        assert_eq!(session_script("", "   "), "");
    }
}
