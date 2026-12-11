use crate::domain::{
    find_host, ConnectionBackend, LogLevel, TabKind, Tunnel, TunnelKind, TunnelProfile, TunnelState,
};
use crate::ssh::TunnelMode;

use super::ShellCoreApp;

struct TunnelSpec {
    mode: TunnelMode,
    bind_address: String,
    bind_port: u16,
    target_host: String,
    target_port: u16,
}

impl ShellCoreApp {
    pub fn tunnel_target_host(&self) -> Option<crate::domain::Host> {
        self.active_host_clone()
            .filter(|host| {
                host.backend == ConnectionBackend::Ssh && self.connected_hosts.contains(&host.id)
            })
            .or_else(|| {
                self.connected_hosts.iter().find_map(|host_id| {
                    find_host(&self.hosts, *host_id)
                        .filter(|host| host.backend == ConnectionBackend::Ssh)
                        .cloned()
                })
            })
    }

    pub fn any_ssh_host(&self) -> Option<crate::domain::Host> {
        let mut hosts = Vec::new();
        crate::domain::flatten_hosts(&self.hosts, "", &mut hosts);
        hosts.into_iter().find_map(|(id, _)| {
            find_host(&self.hosts, id)
                .filter(|host| host.backend == ConnectionBackend::Ssh)
                .cloned()
        })
    }

    pub fn start_tunnel(&mut self) {
        let host = match self.tunnel_profile_host_id {
            Some(host_id) => find_host(&self.hosts, host_id)
                .filter(|host| {
                    host.backend == ConnectionBackend::Ssh
                        && self.connected_hosts.contains(&host.id)
                })
                .cloned(),
            None => self.tunnel_target_host(),
        };
        let Some(host) = host else {
            self.toast(self.t("tunnel_no_session"));
            return;
        };
        let Some(spec) = self.tunnel_form_spec() else {
            self.toast(self.t("tunnel_invalid"));
            return;
        };
        self.start_tunnel_on_host(host.id, &spec, None);
    }

    pub fn save_tunnel_profile(&mut self) {
        let host = self
            .tunnel_profile_host_id
            .and_then(|host_id| find_host(&self.hosts, host_id))
            .filter(|host| host.backend == ConnectionBackend::Ssh)
            .cloned()
            .or_else(|| {
                self.active_host_clone()
                    .filter(|host| host.backend == ConnectionBackend::Ssh)
            })
            .or_else(|| self.any_ssh_host());
        let Some(host) = host else {
            self.toast(self.t("tunnel_no_host"));
            return;
        };
        let Some(spec) = self.tunnel_form_spec() else {
            self.toast(self.t("tunnel_invalid"));
            return;
        };
        let kind = tunnel_kind(spec.mode);
        let existing = self.tunnel_profiles.iter().position(|profile| {
            profile.host_id == host.id
                && profile.kind == kind
                && profile.bind_address == spec.bind_address
                && profile.bind_port == spec.bind_port
                && (kind.is_dynamic()
                    || (profile.target_host == spec.target_host
                        && profile.target_port == spec.target_port))
        });
        let id = if let Some(index) = existing {
            let profile = &mut self.tunnel_profiles[index];
            profile.auto_start = self.tunnel_auto_start;
            profile.id
        } else {
            let id = self.next_tunnel_profile_id;
            self.next_tunnel_profile_id += 1;
            self.tunnel_profiles.push(TunnelProfile {
                id,
                host_id: host.id,
                kind,
                bind_address: spec.bind_address.clone(),
                bind_port: spec.bind_port,
                target_host: spec.target_host.clone(),
                target_port: spec.target_port,
                auto_start: self.tunnel_auto_start,
            });
            id
        };
        self.persist_tunnel_profile(id);
        self.toast(self.t("tunnel_profile_saved"));
    }

    pub fn start_tunnel_profile(&mut self, profile_id: u64) {
        let Some(profile) = self
            .tunnel_profiles
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned()
        else {
            return;
        };
        if !self.connected_hosts.contains(&profile.host_id) {
            self.toast(self.t("tunnel_no_session"));
            return;
        }
        if self.tunnel_profile_running(profile_id) {
            self.toast(self.t("tunnel_already_running"));
            return;
        }
        let spec = TunnelSpec {
            mode: tunnel_mode(profile.kind),
            bind_address: profile.bind_address,
            bind_port: profile.bind_port,
            target_host: profile.target_host,
            target_port: profile.target_port,
        };
        self.start_tunnel_on_host(profile.host_id, &spec, Some(profile_id));
    }

    pub fn delete_tunnel_profile(&mut self, profile_id: u64) {
        let Some(index) = self
            .tunnel_profiles
            .iter()
            .position(|profile| profile.id == profile_id)
        else {
            return;
        };
        self.tunnel_profiles.remove(index);
        let result = self
            .storage
            .as_mut()
            .map(|storage| storage.delete_tunnel_profile(profile_id));
        if let Some(Err(error)) = result {
            self.log(LogLevel::Error, error);
        }
        self.toast(self.t("tunnel_profile_deleted"));
    }

    pub fn set_tunnel_profile_auto_start(&mut self, profile_id: u64, enabled: bool) {
        let Some(profile) = self
            .tunnel_profiles
            .iter_mut()
            .find(|profile| profile.id == profile_id)
        else {
            return;
        };
        if profile.auto_start == enabled {
            return;
        }
        profile.auto_start = enabled;
        self.persist_tunnel_profile(profile_id);
    }

    pub(crate) fn start_auto_tunnels(&mut self, host_id: u64) {
        let profiles = self
            .tunnel_profiles
            .iter()
            .filter(|profile| profile.host_id == host_id && profile.auto_start)
            .cloned()
            .collect::<Vec<_>>();
        for profile in profiles {
            if self.tunnel_profile_running(profile.id) {
                continue;
            }
            let spec = TunnelSpec {
                mode: tunnel_mode(profile.kind),
                bind_address: profile.bind_address.clone(),
                bind_port: profile.bind_port,
                target_host: profile.target_host.clone(),
                target_port: profile.target_port,
            };
            self.start_tunnel_on_host(host_id, &spec, Some(profile.id));
        }
    }

    fn tunnel_profile_running(&self, profile_id: u64) -> bool {
        self.tunnels.iter().any(|tunnel| {
            tunnel.profile_id == Some(profile_id)
                && !matches!(tunnel.state, TunnelState::Error | TunnelState::Stopped)
                && self.ssh.has_session(tunnel.tab_id)
        })
    }

    fn persist_tunnel_profile(&mut self, profile_id: u64) {
        let Some(profile) = self
            .tunnel_profiles
            .iter()
            .find(|profile| profile.id == profile_id)
            .cloned()
        else {
            return;
        };
        let result = self
            .storage
            .as_mut()
            .map(|storage| storage.save_tunnel_profile(&profile));
        if let Some(Err(error)) = result {
            self.log(LogLevel::Error, error);
        }
    }

    fn tunnel_form_spec(&self) -> Option<TunnelSpec> {
        let bind_address = self.tunnel_bind_address.trim().to_owned();
        let bind_port = self.tunnel_bind_port.trim().parse::<u16>().ok()?;
        let target_host = self.tunnel_target_host.trim().to_owned();
        let target_port = if self.tunnel_mode == TunnelMode::Dynamic {
            0
        } else {
            self.tunnel_target_port.trim().parse::<u16>().ok()?
        };
        let target_required = self.tunnel_mode != TunnelMode::Dynamic;
        if bind_address.is_empty()
            || bind_port == 0
            || (target_required && (target_host.is_empty() || target_port == 0))
        {
            return None;
        }
        Some(TunnelSpec {
            mode: self.tunnel_mode,
            bind_address,
            bind_port,
            target_host,
            target_port,
        })
    }

    fn tunnel_session_for_host(&self, host_id: u64) -> Option<u64> {
        let preferred = self
            .workspace
            .all_tabs()
            .into_iter()
            .filter(|tab| {
                tab.host_id == host_id
                    && tab.kind == TabKind::Terminal
                    && self.ssh.has_session(tab.id)
            })
            .max_by_key(|tab| tab.id)
            .map(|tab| tab.id);
        preferred.or_else(|| {
            self.ssh
                .session_tab_ids_for_host(host_id)
                .into_iter()
                .next()
        })
    }

    fn start_tunnel_on_host(
        &mut self,
        host_id: u64,
        spec: &TunnelSpec,
        profile_id: Option<u64>,
    ) -> bool {
        let local = format!("{}:{}", spec.bind_address, spec.bind_port);
        let remote = if spec.mode == TunnelMode::Dynamic {
            "SOCKS5".to_owned()
        } else {
            format!("{}:{}", spec.target_host, spec.target_port)
        };
        let kind = match spec.mode {
            TunnelMode::Local => "L",
            TunnelMode::Remote => "R",
            TunnelMode::Dynamic => "D",
        };
        let already_running = self.tunnels.iter().any(|tunnel| {
            tunnel.host_id == host_id
                && tunnel.kind == kind
                && tunnel.local == local
                && tunnel.remote == remote
                && !matches!(tunnel.state, TunnelState::Error | TunnelState::Stopped)
                && self.ssh.has_session(tunnel.tab_id)
        });
        if already_running {
            self.toast(self.t("tunnel_already_running"));
            return false;
        }
        let stale = self
            .tunnels
            .iter()
            .filter(|tunnel| {
                tunnel.host_id == host_id
                    && tunnel.kind == kind
                    && tunnel.local == local
                    && tunnel.remote == remote
            })
            .filter(|tunnel| {
                matches!(tunnel.state, TunnelState::Error | TunnelState::Stopped)
                    || !self.ssh.has_session(tunnel.tab_id)
            })
            .map(|tunnel| tunnel.id)
            .collect::<Vec<_>>();
        self.tunnels.retain(|tunnel| !stale.contains(&tunnel.id));
        let Some(tab_id) = self.tunnel_session_for_host(host_id) else {
            self.toast(self.t("tunnel_no_session"));
            return false;
        };
        let id = self.next_tunnel_id;
        self.next_tunnel_id += 1;
        self.tunnels.push(Tunnel {
            id,
            tab_id,
            host_id,
            profile_id,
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
            spec.mode,
            spec.bind_address.clone(),
            spec.bind_port,
            spec.target_host.clone(),
            spec.target_port,
        ) {
            if let Some(tunnel) = self.tunnels.iter_mut().find(|tunnel| tunnel.id == id) {
                tunnel.state = TunnelState::Error;
            }
            self.toast(self.t("tunnel_failed"));
            return false;
        }
        self.log(
            LogLevel::Info,
            format!(
                "Starting {kind} tunnel {}:{} -> {remote}.",
                spec.bind_address, spec.bind_port
            ),
        );
        true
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

fn tunnel_kind(mode: TunnelMode) -> TunnelKind {
    match mode {
        TunnelMode::Local => TunnelKind::Local,
        TunnelMode::Remote => TunnelKind::Remote,
        TunnelMode::Dynamic => TunnelKind::Dynamic,
    }
}

fn tunnel_mode(kind: TunnelKind) -> TunnelMode {
    match kind {
        TunnelKind::Local => TunnelMode::Local,
        TunnelKind::Remote => TunnelMode::Remote,
        TunnelKind::Dynamic => TunnelMode::Dynamic,
    }
}
