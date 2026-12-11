use std::time::{Duration, Instant};

use crate::app::ShellCoreApp;
use crate::domain::{
    find_host, find_host_mut, ConnectionBackend, HostStatus, LogLevel, RdpConnectionMode,
    SessionTab, TabKind,
};
use crate::ssh::bastion::BastionContext;
use crate::ssh::SessionPlan;

const MAX_RECONNECT_ATTEMPTS: u32 = 5;

impl ShellCoreApp {
    pub fn ensure_connected(&mut self, host_id: u64) {
        if self.connected_hosts.contains(&host_id) {
            return;
        }
        let Some(current_status) = find_host(&self.hosts, host_id).map(|host| host.status) else {
            return;
        };
        if current_status == HostStatus::Connecting {
            return;
        }
        if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
            host.status = HostStatus::Connecting;
            host.latency_ms = None;
        }
        self.active_host_id = Some(host_id);
        if let Some(host) = find_host(&self.hosts, host_id) {
            self.log(
                LogLevel::Info,
                format!("Connecting to {}...", host.address()),
            );
        }
    }

    pub fn disconnect_host(&mut self, host_id: u64) {
        let Some(host) = find_host(&self.hosts, host_id).cloned() else {
            return;
        };
        self.manual_disconnects.insert(host_id);
        self.cancel_reconnect(host_id);
        let terminal_tabs = self.ssh.session_tab_ids_for_host(host_id);
        self.ssh.disconnect_host(host_id);
        self.rdp.disconnect_host(host_id);
        self.connected_hosts.remove(&host_id);
        if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
            host.status = HostStatus::Offline;
            host.latency_ms = None;
        }
        for tab_id in terminal_tabs {
            if let Some(tab) = self.workspace.find_tab_mut(tab_id) {
                if tab.kind == TabKind::Terminal {
                    tab.terminal.ensure_new_line();
                    tab.terminal.write_text("\x1b[33m[Disconnected]\x1b[0m\r\n");
                    tab.scroll_to_bottom = true;
                }
            }
        }
        self.log(
            LogLevel::Warning,
            format!("Disconnected from {}.", host.address()),
        );
        self.toast(format!("Disconnected {}", host.name));
    }

    pub fn reconnect_active(&mut self) {
        let Some(host) = self.active_host_clone() else {
            self.open_quick_connect();
            return;
        };
        self.cancel_reconnect(host.id);
        self.manual_disconnects.remove(&host.id);
        self.reconnect_host(host.id);
    }

    pub fn reconnect_host(&mut self, host_id: u64) {
        self.ssh.disconnect_host(host_id);
        self.rdp.disconnect_host(host_id);
        self.connected_hosts.remove(&host_id);
        if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
            // Let `ensure_connected` report the new attempt once instead of
            // marking the host as connecting before it can log the transition.
            host.status = HostStatus::Offline;
            host.latency_ms = None;
        }
        let tab_ids = self.host_tab_ids(host_id);
        for tab_id in tab_ids {
            self.start_tab_session(tab_id);
        }
    }

    pub(crate) fn schedule_reconnect(&mut self, host_id: u64) {
        if !self.settings.auto_reconnect
            || self.manual_disconnects.contains(&host_id)
            || self.pending_reconnects.contains_key(&host_id)
        {
            return;
        }
        let attempts = self.reconnect_attempts.get(&host_id).copied().unwrap_or(0);
        if attempts >= MAX_RECONNECT_ATTEMPTS {
            self.log(
                LogLevel::Error,
                format!("Auto reconnect gave up after {MAX_RECONNECT_ATTEMPTS} attempts."),
            );
            self.toast(self.t("auto_reconnect_failed"));
            return;
        }
        let attempt = attempts + 1;
        self.reconnect_attempts.insert(host_id, attempt);
        let delay = reconnect_delay(attempt);
        self.pending_reconnects
            .insert(host_id, Instant::now() + Duration::from_secs(delay));
        self.log(
            LogLevel::Warning,
            format!(
                "Connection lost; reconnecting in {delay}s (attempt {attempt}/{MAX_RECONNECT_ATTEMPTS})."
            ),
        );
        if attempt == 1 {
            self.toast(self.t("auto_reconnect_scheduled"));
        }
    }

    pub(crate) fn cancel_reconnect(&mut self, host_id: u64) {
        self.pending_reconnects.remove(&host_id);
        self.reconnect_attempts.remove(&host_id);
    }

    pub(crate) fn cancel_all_reconnects(&mut self) {
        self.pending_reconnects.clear();
        self.reconnect_attempts.clear();
    }

    pub(crate) fn process_startup_commands(&mut self) {
        if self.pending_startup_commands.is_empty() {
            return;
        }
        let now = Instant::now();
        let due = self
            .pending_startup_commands
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(tab_id, _)| *tab_id)
            .collect::<Vec<_>>();
        for tab_id in due {
            let Some((_, command)) = self.pending_startup_commands.remove(&tab_id) else {
                continue;
            };
            let Some(tab) = self.workspace.find_tab(tab_id) else {
                continue;
            };
            if tab.kind != TabKind::Terminal
                || !self.connected_hosts.contains(&tab.host_id)
                || !self.ssh.has_session(tab_id)
            {
                continue;
            }
            let mut bytes = command.replace('\r', "").replace('\n', "\r").into_bytes();
            bytes.push(b'\r');
            if self.ssh.send_input(tab_id, bytes) {
                self.log(
                    LogLevel::Info,
                    format!("Startup command sent to {}.", tab.title),
                );
            }
        }
    }

    pub(crate) fn process_reconnects(&mut self) {
        if self.pending_reconnects.is_empty() {
            return;
        }
        let now = Instant::now();
        let due = self
            .pending_reconnects
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(host_id, _)| *host_id)
            .collect::<Vec<_>>();
        for host_id in due {
            self.pending_reconnects.remove(&host_id);
            let has_terminal = self.host_tab_ids(host_id).into_iter().any(|tab_id| {
                self.workspace
                    .find_tab(tab_id)
                    .is_some_and(|tab| tab.kind == TabKind::Terminal)
            });
            if !has_terminal
                || self.manual_disconnects.contains(&host_id)
                || !self.settings.auto_reconnect
            {
                self.cancel_reconnect(host_id);
                continue;
            }
            let attempt = self.reconnect_attempts.get(&host_id).copied().unwrap_or(0);
            self.log(
                LogLevel::Info,
                format!("Auto reconnect attempt {attempt}/{MAX_RECONNECT_ATTEMPTS}."),
            );
            self.reconnect_host(host_id);
        }
    }

    pub fn start_tab_session(&mut self, tab_id: u64) {
        if let Some(tab) = self.workspace.find_tab_mut(tab_id) {
            if tab.kind == TabKind::Sftp {
                tab.remote_loading = true;
                tab.remote_error = None;
                tab.remote_request_path = tab.remote_cwd.clone();
            } else if tab.kind == TabKind::Terminal {
                // A reconnect must never append the new shell banner to the
                // previous prompt line.
                tab.terminal.ensure_new_line();
                tab.scroll_to_bottom = true;
            }
        }
        let Some(tab) = self.workspace.find_tab(tab_id).cloned() else {
            return;
        };
        self.start_session(&tab);
    }

    pub fn sync_session_logging(&mut self) {
        if !self.settings.session_logging {
            self.session_log.stop_all();
            return;
        }
        let sessions = self
            .workspace
            .all_tabs()
            .into_iter()
            .filter(|tab| tab.kind == TabKind::Terminal)
            .filter_map(|tab| {
                find_host(&self.hosts, tab.host_id).map(|host| {
                    (
                        tab.id,
                        tab.session_uid.clone(),
                        host.name.clone(),
                        host.ip.clone(),
                        host.user.clone(),
                        host.address(),
                    )
                })
            })
            .collect::<Vec<_>>();
        for (tab_id, session_uid, name, ip, username, address) in sessions {
            self.session_log
                .start(tab_id, &session_uid, &name, &ip, &username, &address);
        }
    }

    pub fn start_session(&mut self, tab: &SessionTab) {
        let Some(host) = find_host(&self.hosts, tab.host_id).cloned() else {
            return;
        };
        self.note_recent_host(host.id);
        self.manual_disconnects.remove(&host.id);
        if tab.kind == TabKind::Terminal && self.settings.session_logging {
            let address = host.address();
            self.session_log.start(
                tab.id,
                &tab.session_uid,
                &host.name,
                &host.ip,
                &host.user,
                &address,
            );
        }
        if host.backend == ConnectionBackend::Rdp {
            if tab.kind != TabKind::Rdp {
                self.toast(self.t("rdp_sftp_unavailable"));
                return;
            }
            self.ensure_connected(host.id);
            self.rdp_compat_retried.remove(&tab.id);
            let desktop_width = crate::rdp::DEFAULT_DESKTOP_WIDTH;
            let desktop_height = crate::rdp::DEFAULT_DESKTOP_HEIGHT;
            let result = match host.rdp_mode.resolve(host.os) {
                RdpConnectionMode::Compatibility => {
                    self.rdp
                        .open_compat(tab.id, &host, desktop_width, desktop_height)
                }
                RdpConnectionMode::Auto | RdpConnectionMode::GraphicsPipeline => {
                    self.rdp.open(tab.id, &host, desktop_width, desktop_height)
                }
            };
            if let Err(error) = result {
                self.log(LogLevel::Error, error);
                if let Some(host) = find_host_mut(&mut self.hosts, host.id) {
                    host.status = HostStatus::Error;
                }
            }
            return;
        }
        if host.backend == ConnectionBackend::LocalWsl {
            if tab.kind != TabKind::Terminal {
                self.toast(self.t("wsl_sftp_unavailable"));
                return;
            }
            self.ensure_connected(host.id);
            let (rows, cols) = tab.terminal.size();
            let result = self.ssh.open_local_terminal(
                tab.id,
                host.clone(),
                u32::from(cols),
                u32::from(rows),
            );
            if let Err(error) = result {
                self.log(LogLevel::Error, error);
                if let Some(host) = find_host_mut(&mut self.hosts, host.id) {
                    host.status = HostStatus::Error;
                }
            }
            return;
        }
        let (transport, bastion) = match host.bastion_id {
            Some(bastion_id) => {
                let bastion_host = find_host(&self.hosts, bastion_id).cloned();
                let Some(bastion_host) = bastion_host.filter(|bastion| {
                    bastion.backend == ConnectionBackend::Ssh
                        && bastion.bastion_kind.is_enabled()
                }) else {
                    if let Some(host) = find_host_mut(&mut self.hosts, tab.host_id) {
                        host.status = HostStatus::Error;
                    }
                    let message = self.t("bastion_missing").to_owned();
                    self.log(LogLevel::Error, message.clone());
                    tab.terminal
                        .write_text(&format!("Connection failed: {message}\r\n"));
                    return;
                };
                let context = BastionContext {
                    asset_selector: if host.asset_selector.trim().is_empty() {
                        host.ip.clone()
                    } else {
                        host.asset_selector.trim().to_owned()
                    },
                    target_user: host.user.clone(),
                    target_password: host.secret.clone(),
                    ready_pattern: Some(host.ready_pattern.trim().to_owned())
                        .filter(|pattern| !pattern.is_empty()),
                };
                (bastion_host, Some(context))
            }
            None => (host.clone(), None),
        };
        let auth = match self.resolve_ssh_auth(&transport) {
            Ok(auth) => auth,
            Err(error) => {
                if let Some(host) = find_host_mut(&mut self.hosts, tab.host_id) {
                    host.status = HostStatus::Error;
                }
                self.log(LogLevel::Error, error.clone());
                tab.terminal
                    .write_text(&format!("Connection failed: {error}\r\n"));
                return;
            }
        };
        let jump = match self.resolve_ssh_jump(&transport) {
            Ok(jump) => jump,
            Err(error) => {
                if let Some(host) = find_host_mut(&mut self.hosts, tab.host_id) {
                    host.status = HostStatus::Error;
                }
                self.log(LogLevel::Error, error.clone());
                tab.terminal
                    .write_text(&format!("Connection failed: {error}\r\n"));
                return;
            }
        };
        self.ensure_connected(host.id);
        let result = match tab.kind {
            TabKind::Terminal => {
                let (rows, cols) = tab.terminal.size();
                let plan = SessionPlan {
                    target: host.clone(),
                    transport,
                    bastion,
                };
                self.ssh.open_terminal(
                    tab.id,
                    plan,
                    auth,
                    jump,
                    u32::from(cols),
                    u32::from(rows),
                )
            }
            TabKind::Sftp => {
                if host.via_bastion() {
                    self.toast(self.t("bastion_sftp_unsupported"));
                    return;
                }
                self.ssh.open_sftp(tab.id, host.clone(), auth, jump)
            }
            TabKind::Rdp => return,
        };
        if let Err(error) = result {
            self.log(LogLevel::Error, error);
            if let Some(host) = find_host_mut(&mut self.hosts, host.id) {
                host.status = HostStatus::Error;
            }
        }
    }
}

fn reconnect_delay(attempt: u32) -> u64 {
    match attempt {
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 16,
        _ => 30,
    }
}

#[cfg(test)]
mod tests {
    use super::reconnect_delay;

    #[test]
    fn reconnect_delay_backs_off_and_caps() {
        assert_eq!(reconnect_delay(1), 2);
        assert_eq!(reconnect_delay(2), 4);
        assert_eq!(reconnect_delay(3), 8);
        assert_eq!(reconnect_delay(4), 16);
        assert_eq!(reconnect_delay(5), 30);
        assert_eq!(reconnect_delay(9), 30);
    }
}
