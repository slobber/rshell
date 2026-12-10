use crate::domain::{ConnectionBackend, LogLevel, TabKind, Tunnel, TunnelState};
use crate::ssh::TunnelMode;

use super::ShellCoreApp;

impl ShellCoreApp {
    pub fn start_tunnel(&mut self) {
        let Some(host) = self.active_host_clone() else {
            self.toast(self.t("tunnel_no_session"));
            return;
        };
        if host.backend != ConnectionBackend::Ssh || !self.connected_hosts.contains(&host.id) {
            self.toast(self.t("tunnel_no_session"));
            return;
        }
        let preferred = self
            .workspace
            .all_tabs()
            .into_iter()
            .filter(|tab| {
                tab.host_id == host.id
                    && tab.kind == TabKind::Terminal
                    && self.ssh.has_session(tab.id)
            })
            .max_by_key(|tab| tab.id)
            .map(|tab| tab.id);
        let Some(tab_id) = preferred.or_else(|| {
            self.ssh
                .session_tab_ids_for_host(host.id)
                .into_iter()
                .next()
        }) else {
            self.toast(self.t("tunnel_no_session"));
            return;
        };
        let Ok(bind_port) = self.tunnel_bind_port.trim().parse::<u16>() else {
            self.toast(self.t("tunnel_invalid"));
            return;
        };
        let bind_address = self.tunnel_bind_address.trim().to_owned();
        let target_host = self.tunnel_target_host.trim().to_owned();
        let target_port = if self.tunnel_mode == TunnelMode::Dynamic {
            0
        } else {
            let Ok(port) = self.tunnel_target_port.trim().parse::<u16>() else {
                self.toast(self.t("tunnel_invalid"));
                return;
            };
            port
        };
        let target_required = self.tunnel_mode != TunnelMode::Dynamic;
        if bind_address.is_empty()
            || bind_port == 0
            || (target_required && (target_host.is_empty() || target_port == 0))
        {
            self.toast(self.t("tunnel_invalid"));
            return;
        }
        let id = self.next_tunnel_id;
        self.next_tunnel_id += 1;
        let local = format!("{bind_address}:{bind_port}");
        let remote = if target_required {
            format!("{target_host}:{target_port}")
        } else {
            "SOCKS5".to_owned()
        };
        let kind = match self.tunnel_mode {
            TunnelMode::Local => "L",
            TunnelMode::Remote => "R",
            TunnelMode::Dynamic => "D",
        };
        self.tunnels.push(Tunnel {
            id,
            tab_id,
            host_id: host.id,
            name: format!("{kind} {local} → {remote}"),
            kind: kind.to_owned(),
            local,
            remote: remote.clone(),
            state: TunnelState::Connecting,
            traffic: "0 B".to_owned(),
        });
        if !self.ssh.start_tunnel(
            tab_id,
            id,
            self.tunnel_mode,
            bind_address.clone(),
            bind_port,
            target_host,
            target_port,
        ) {
            if let Some(tunnel) = self.tunnels.iter_mut().find(|tunnel| tunnel.id == id) {
                tunnel.state = TunnelState::Error;
            }
            self.toast(self.t("tunnel_failed"));
            return;
        }
        self.log(
            LogLevel::Info,
            format!("Starting {kind} tunnel {bind_address}:{bind_port} -> {remote}."),
        );
    }

    pub fn stop_tunnel(&mut self, tunnel_id: u64) {
        let Some(tunnel) = self
            .tunnels
            .iter()
            .find(|tunnel| tunnel.id == tunnel_id)
            .cloned()
        else {
            return;
        };
        let _ = self.ssh.stop_tunnel(tunnel.tab_id, tunnel_id);
        self.tunnels.retain(|tunnel| tunnel.id != tunnel_id);
        self.log(LogLevel::Info, format!("Stopped tunnel {}.", tunnel.name));
    }
}
