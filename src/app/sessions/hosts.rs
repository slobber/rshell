use std::collections::HashSet;

use crate::app::{FolderDraft, HostDraft, ShellCoreApp, TreeItem};
use crate::domain::{
    find_folder, find_folder_mut, find_host, find_host_mut, next_host_id, AuthKind, BastionKind,
    ConnectionBackend, Host, HostFolder, HostStatus, KeySource, LogLevel,
};

impl ShellCoreApp {
    pub fn open_edit_host(&mut self, host_id: u64) {
        let Some(host) = find_host(&self.hosts, host_id).cloned() else {
            return;
        };
        self.active_host_id = Some(host_id);
        self.host_dialog = Some(HostDraft {
            editing_id: Some(host.id),
            title: self.t("edit_connection").to_owned(),
            name: host.name,
            backend: host.backend,
            os: host.os,
            wsl_distro: host.wsl_distro.unwrap_or_default(),
            ip: host.ip,
            port: host.port.to_string(),
            user: host.user,
            auth: host.auth,
            key_source: host.key_source,
            key_id: host.key_id,
            secret: host.secret,
            folder_id: Some(host.folder_id),
            gateway: host.gateway,
            jump_host_id: host.jump_host_id,
            bastion_kind: host.bastion_kind,
            bastion_id: host.bastion_id,
            asset_selector: host.asset_selector,
            ready_pattern: host.ready_pattern,
            environment: host.environment,
            note: host.note,
            startup_command: host.startup_command,
            env_vars: host.env_vars,
            color: host.color,
            keep_alive: host.keep_alive.to_string(),
            tab: crate::app::HostDialogTab::Basic,
            quick: false,
            connect_after_save: false,
        });
    }

    pub fn add_host(&mut self, draft: HostDraft) {
        let folder_id = match draft.folder_id {
            Some(id) if find_folder(&self.hosts, id).is_some() => id,
            _ => max_folder_id(&self.hosts) + 1,
        };
        let id = next_host_id(&self.hosts);
        let mut draft = draft;
        draft.jump_host_id = valid_jump_host_id(&self.hosts, draft.jump_host_id, id);
        draft.bastion_id = valid_bastion_id(&self.hosts, draft.bastion_id, id);
        let host = match host_from_draft(&draft, id, folder_id, None) {
            Ok(host) => host,
            Err(message) => {
                self.toast(message);
                return;
            }
        };
        if find_folder(&self.hosts, folder_id).is_none() {
            let mut folder = HostFolder::new(folder_id, "Sessions");
            folder.sort_order = self.hosts.len() as i64;
            self.hosts.push(folder);
        }
        let name = host.name.clone();
        let address = host.address();
        if let Some(folder) = find_folder_mut(&mut self.hosts, folder_id) {
            folder.hosts.push(host);
        }
        self.active_host_id = Some(id);
        self.persist_hosts();
        self.log(LogLevel::Info, format!("Host added: {name} ({address})"));
        self.toast(self.t("host_added"));
        if draft.connect_after_save {
            self.new_terminal_tab_for_host(id);
        }
    }

    pub fn save_host(&mut self, draft: HostDraft) {
        if draft.editing_id.is_some() {
            self.update_host(draft);
        } else {
            self.add_host(draft);
        }
    }

    fn update_host(&mut self, draft: HostDraft) {
        let Some(host_id) = draft.editing_id else {
            return;
        };
        let Some(existing) = find_host(&self.hosts, host_id).cloned() else {
            self.toast("Host no longer exists");
            return;
        };
        let folder_id = draft
            .folder_id
            .filter(|id| find_folder(&self.hosts, *id).is_some())
            .unwrap_or(existing.folder_id);
        let was_connected = self.connected_hosts.contains(&host_id)
            || self.ssh.session_count_for_host(host_id) > 0
            || self.rdp.session_count_for_host(host_id) > 0;
        let mut draft = draft;
        draft.jump_host_id = valid_jump_host_id(&self.hosts, draft.jump_host_id, host_id);
        draft.bastion_id = valid_bastion_id(&self.hosts, draft.bastion_id, host_id);
        let mut updated = match host_from_draft(&draft, host_id, folder_id, Some(&existing)) {
            Ok(host) => host,
            Err(message) => {
                self.toast(message);
                return;
            }
        };
        let bastion_references = count_bastion_references(&self.hosts, host_id);
        if bastion_references > 0 {
            let message = self
                .t("bastion_in_use")
                .replace("{count}", &bastion_references.to_string());
            if existing.bastion_kind.is_enabled() && updated.bastion_kind == BastionKind::Disabled {
                self.toast(message);
                return;
            }
            if updated.backend != ConnectionBackend::Ssh {
                self.toast(message);
                return;
            }
        }
        updated.status = if was_connected {
            HostStatus::Online
        } else {
            HostStatus::Offline
        };
        updated.latency_ms = if was_connected {
            existing.latency_ms
        } else {
            None
        };
        let name = updated.name.clone();
        let address = updated.address();
        let connection_changed = existing.ip != updated.ip
            || existing.port != updated.port
            || existing.user != updated.user
            || existing.auth != updated.auth
            || existing.key_source != updated.key_source
            || existing.key_id != updated.key_id
            || existing.secret != updated.secret
            || existing.gateway != updated.gateway
            || existing.jump_host_id != updated.jump_host_id
            || existing.keep_alive != updated.keep_alive
            || existing.backend != updated.backend
            || existing.wsl_distro != updated.wsl_distro;
        let endpoint_changed = existing.ip != updated.ip
            || existing.port != updated.port
            || existing.gateway != updated.gateway
            || existing.jump_host_id != updated.jump_host_id
            || existing.backend != updated.backend
            || existing.os != updated.os
            || existing.wsl_distro != updated.wsl_distro;
        if endpoint_changed {
            updated.rdp_mode = crate::domain::RdpConnectionMode::Auto;
        }

        update_tab_titles(&mut self.workspace.root, host_id, &existing.name, &name);
        if existing.folder_id == folder_id {
            if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                *host = updated;
            }
        } else if take_host(&mut self.hosts, host_id).is_some() {
            if let Some(folder) = find_folder_mut(&mut self.hosts, folder_id) {
                folder.hosts.push(updated);
            }
        }
        self.active_host_id = Some(host_id);
        self.persist_hosts();
        self.log(LogLevel::Info, format!("Host updated: {name} ({address})"));
        self.toast(self.t("connection_updated"));

        if was_connected && connection_changed {
            self.ssh.disconnect_host(host_id);
            self.rdp.disconnect_host(host_id);
            self.connected_hosts.remove(&host_id);
            let tab_ids = self.host_tab_ids(host_id);
            for tab_id in tab_ids {
                self.start_tab_session(tab_id);
            }
        }
    }

    pub fn add_folder(&mut self, draft: FolderDraft) {
        if draft.name.trim().is_empty() {
            return;
        }
        let id = max_folder_id(&self.hosts) + 1;
        let mut folder = HostFolder::new(id, draft.name.trim());
        folder.parent_id = draft.parent_id;
        folder.sort_order = 0;
        if let Some(parent_id) = draft.parent_id {
            if let Some(parent) = find_folder_mut(&mut self.hosts, parent_id) {
                parent.children.push(folder);
            }
        } else {
            self.hosts.push(folder);
        }
        self.persist_hosts();
        self.toast(self.t("folder_added"));
    }

    pub fn rename_tree_item(&mut self, item: TreeItem, name: String) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        match item {
            TreeItem::Host(host_id) => {
                let Some(existing) = find_host(&self.hosts, host_id).cloned() else {
                    return;
                };
                if existing.name == name {
                    return;
                }
                if let Some(host) = find_host_mut(&mut self.hosts, host_id) {
                    host.name = name.to_owned();
                }
                update_tab_titles(&mut self.workspace.root, host_id, &existing.name, name);
                self.log(
                    LogLevel::Info,
                    format!("Host renamed: {} -> {name}", existing.name),
                );
                self.toast(self.t("host_renamed"));
            }
            TreeItem::Folder(folder_id) => {
                let Some(folder) = find_folder_mut(&mut self.hosts, folder_id) else {
                    return;
                };
                if folder.title == name {
                    return;
                }
                folder.title = name.to_owned();
                self.toast(self.t("folder_renamed"));
            }
        }
        self.persist_hosts();
    }

    pub fn delete_host(&mut self, host_id: u64) {
        let Some(host) = find_host(&self.hosts, host_id).cloned() else {
            return;
        };
        let references = count_bastion_references(&self.hosts, host_id);
        if references > 0 {
            let message = self
                .t("bastion_in_use")
                .replace("{count}", &references.to_string());
            self.toast(message);
            return;
        }
        for tab_id in self.host_tab_ids(host_id) {
            self.close_tab(tab_id);
        }
        self.ssh.disconnect_host(host_id);
        self.rdp.disconnect_host(host_id);
        self.connected_hosts.remove(&host_id);
        self.latency_samples.remove(&host_id);
        take_host(&mut self.hosts, host_id);
        for folder in &mut self.hosts {
            clear_jump_reference(folder, host_id);
        }
        self.recent_hosts.retain(|id| *id != host_id);
        self.tunnel_profiles
            .retain(|profile| profile.host_id != host_id);
        if let Some(storage) = &mut self.storage {
            let _ = storage.forget_recent_host(host_id);
            let _ = storage.delete_tunnel_profiles_for_host(host_id);
        }
        if self.active_host_id == Some(host_id) {
            self.active_host_id = first_host_id(&self.hosts);
        }
        if self.active_tree_item == Some(TreeItem::Host(host_id)) {
            self.active_tree_item = None;
        }
        if self
            .tree_rename
            .as_ref()
            .is_some_and(|rename| rename.item == TreeItem::Host(host_id))
        {
            self.tree_rename = None;
        }
        self.persist_hosts();
        self.log(
            LogLevel::Info,
            format!("Deleted host: {} ({})", host.name, host.address()),
        );
        self.toast(self.t("host_deleted"));
    }

    pub fn delete_folder(&mut self, folder_id: u64) {
        let Some(folder) = find_folder(&self.hosts, folder_id).cloned() else {
            return;
        };
        let mut host_ids = Vec::new();
        collect_folder_host_ids(&folder, &mut host_ids);
        let removed = host_ids.iter().copied().collect::<HashSet<_>>();
        let external = bastion_references_outside(&self.hosts, &removed);
        if external > 0 {
            let message = self
                .t("bastion_in_use")
                .replace("{count}", &external.to_string());
            self.toast(message);
            return;
        }

        for host_id in &host_ids {
            for tab_id in self.host_tab_ids(*host_id) {
                self.close_tab(tab_id);
            }
            self.ssh.disconnect_host(*host_id);
            self.rdp.disconnect_host(*host_id);
            self.connected_hosts.remove(host_id);
        }

        if take_folder(&mut self.hosts, folder_id).is_none() {
            return;
        }
        for removed_id in &host_ids {
            for folder in &mut self.hosts {
                clear_jump_reference(folder, *removed_id);
            }
            self.tunnel_profiles
                .retain(|profile| profile.host_id != *removed_id);
            if let Some(storage) = &mut self.storage {
                let _ = storage.delete_tunnel_profiles_for_host(*removed_id);
            }
        }
        if self.active_tree_item.is_some_and(|item| match item {
            TreeItem::Host(id) => host_ids.contains(&id),
            TreeItem::Folder(id) => id == folder_id,
        }) {
            self.active_tree_item = None;
        }
        if self
            .tree_rename
            .as_ref()
            .is_some_and(|rename| match rename.item {
                TreeItem::Host(id) => host_ids.contains(&id),
                TreeItem::Folder(id) => id == folder_id,
            })
        {
            self.tree_rename = None;
        }
        if self
            .active_host_id
            .is_some_and(|host_id| host_ids.contains(&host_id))
        {
            self.active_host_id = first_host_id(&self.hosts);
        }

        self.persist_hosts();
        self.toast(self.t("folder_deleted"));
        self.log(
            LogLevel::Info,
            format!(
                "Deleted folder: {} ({} hosts)",
                folder.title,
                host_ids.len()
            ),
        );
    }

    pub fn move_tree_item(&mut self, item: crate::app::TreeItem, target_folder_id: u64) {
        if find_folder(&self.hosts, target_folder_id).is_none() {
            return;
        }
        let moved = match item {
            crate::app::TreeItem::Host(host_id) => {
                let Some(host) = find_host(&self.hosts, host_id) else {
                    return;
                };
                if host.folder_id == target_folder_id {
                    return;
                }
                if let Some(mut host) = take_host(&mut self.hosts, host_id) {
                    host.folder_id = target_folder_id;
                    if let Some(folder) = find_folder_mut(&mut self.hosts, target_folder_id) {
                        folder.hosts.push(host);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            crate::app::TreeItem::Folder(folder_id) => {
                if folder_id == target_folder_id {
                    return;
                }
                let Some(folder) = find_folder(&self.hosts, folder_id) else {
                    return;
                };
                if find_folder(&folder.children, target_folder_id).is_some() {
                    self.toast(self.t("cannot_move_folder"));
                    return;
                }
                if let Some(mut folder) = take_folder(&mut self.hosts, folder_id) {
                    folder.parent_id = Some(target_folder_id);
                    if let Some(target) = find_folder_mut(&mut self.hosts, target_folder_id) {
                        target.children.push(folder);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        };
        if moved {
            self.persist_hosts();
            self.toast(self.t("item_moved"));
        }
    }

    pub fn move_tree_item_order(&mut self, item: crate::app::TreeItem, offset: isize) {
        let moved = match item {
            crate::app::TreeItem::Host(host_id) => {
                let Some(folder_id) = find_host(&self.hosts, host_id).map(|host| host.folder_id)
                else {
                    return;
                };
                let Some(folder) = find_folder_mut(&mut self.hosts, folder_id) else {
                    return;
                };
                let Some(index) = folder.hosts.iter().position(|host| host.id == host_id) else {
                    return;
                };
                swap_sibling(&mut folder.hosts, index, offset)
            }
            crate::app::TreeItem::Folder(folder_id) => {
                let Some(parent_id) =
                    find_folder(&self.hosts, folder_id).map(|folder| folder.parent_id)
                else {
                    return;
                };
                let siblings = match parent_id {
                    Some(parent_id) => match find_folder_mut(&mut self.hosts, parent_id) {
                        Some(parent) => &mut parent.children,
                        None => return,
                    },
                    None => &mut self.hosts,
                };
                let Some(index) = siblings.iter().position(|folder| folder.id == folder_id) else {
                    return;
                };
                swap_sibling(siblings, index, offset)
            }
        };
        if moved {
            self.persist_hosts();
        }
    }
}

fn swap_sibling<T>(items: &mut [T], index: usize, offset: isize) -> bool {
    let target = index as isize + offset;
    if target < 0 || target as usize >= items.len() {
        return false;
    }
    items.swap(index, target as usize);
    true
}

fn host_from_draft(
    draft: &HostDraft,
    id: u64,
    folder_id: u64,
    existing: Option<&Host>,
) -> Result<Host, String> {
    let name = draft.name.trim();
    let ip = draft.ip.trim();
    let is_wsl = draft.backend == ConnectionBackend::LocalWsl;
    let is_rdp = draft.backend == ConnectionBackend::Rdp;
    if name.is_empty() || (!is_wsl && ip.is_empty()) {
        return Err("Host name and IP are required".to_owned());
    }
    let via_bastion = draft.bastion_id.is_some() && draft.backend == ConnectionBackend::Ssh;
    if via_bastion {
        if draft.bastion_kind.is_enabled() {
            return Err("A bastion target cannot also act as a bastion".to_owned());
        }
        if draft.user.trim().is_empty() {
            return Err("Target user is required for bastion sessions".to_owned());
        }
    }
    let ready_pattern = draft.ready_pattern.trim();
    if !ready_pattern.is_empty() && regex::Regex::new(ready_pattern).is_err() {
        return Err("Login-ready pattern is not a valid regular expression".to_owned());
    }
    let effective_auth = if is_rdp || via_bastion {
        AuthKind::Password
    } else {
        draft.auth
    };

    let fallback_port = existing
        .map(|host| host.port)
        .unwrap_or(if is_rdp { 3389 } else { 22 });
    let port = if is_wsl {
        0
    } else {
        draft.port.parse::<u16>().unwrap_or(fallback_port)
    };
    let fallback_keep_alive = existing.map(|host| host.keep_alive).unwrap_or(30);
    let keep_alive = if is_wsl {
        0
    } else {
        draft
            .keep_alive
            .parse::<u32>()
            .unwrap_or(fallback_keep_alive)
    };
    let secret = if is_rdp {
        draft.secret.clone()
    } else if is_wsl
        || (effective_auth == AuthKind::Key && draft.key_source == KeySource::Managed)
        || effective_auth == AuthKind::Agent
    {
        String::new()
    } else {
        draft.secret.clone()
    };

    Ok(Host {
        id,
        folder_id,
        name: name.to_owned(),
        ip: ip.to_owned(),
        port,
        user: if is_wsl {
            String::new()
        } else {
            draft.user.trim().to_owned()
        },
        auth: effective_auth,
        key_source: draft.key_source,
        key_id: if is_wsl || is_rdp || via_bastion {
            None
        } else {
            draft.key_id
        },
        secret,
        gateway: if is_wsl {
            "direct".to_owned()
        } else {
            draft.gateway.clone()
        },
        jump_host_id: if is_wsl || is_rdp || via_bastion {
            None
        } else {
            draft.jump_host_id
        },
        bastion_kind: if draft.backend == ConnectionBackend::Ssh
            && draft.bastion_kind.is_enabled()
            && draft.bastion_id.is_none()
        {
            draft.bastion_kind
        } else {
            BastionKind::Disabled
        },
        bastion_id: if via_bastion {
            draft.bastion_id
        } else {
            None
        },
        asset_selector: if via_bastion {
            draft.asset_selector.trim().to_owned()
        } else {
            String::new()
        },
        ready_pattern: ready_pattern.to_owned(),
        environment: draft.environment.clone(),
        note: draft.note.trim().to_owned(),
        startup_command: draft.startup_command.trim().to_owned(),
        env_vars: draft.env_vars.trim().to_owned(),
        color: draft.color,
        keep_alive,
        backend: draft.backend,
        os: draft.os,
        wsl_distro: if is_wsl {
            Some(draft.wsl_distro.trim().to_owned()).filter(|value| !value.is_empty())
        } else {
            None
        },
        status: HostStatus::Offline,
        latency_ms: None,
        rdp_mode: existing.map(|host| host.rdp_mode).unwrap_or_default(),
        credentials_unavailable: false,
    })
}

fn take_host(folders: &mut [HostFolder], host_id: u64) -> Option<Host> {
    for folder in folders.iter_mut() {
        if let Some(index) = folder.hosts.iter().position(|host| host.id == host_id) {
            return Some(folder.hosts.remove(index));
        }
        if let Some(host) = take_host(&mut folder.children, host_id) {
            return Some(host);
        }
    }
    None
}

fn take_folder(folders: &mut Vec<HostFolder>, folder_id: u64) -> Option<HostFolder> {
    if let Some(index) = folders.iter().position(|folder| folder.id == folder_id) {
        return Some(folders.remove(index));
    }
    for folder in folders.iter_mut() {
        if let Some(found) = take_folder(&mut folder.children, folder_id) {
            return Some(found);
        }
    }
    None
}

fn update_tab_titles(
    node: &mut crate::domain::SplitNode,
    host_id: u64,
    old_name: &str,
    new_name: &str,
) {
    match node {
        crate::domain::SplitNode::Leaf(pane) => {
            for tab in &mut pane.tabs {
                if tab.host_id == host_id && tab.title == old_name {
                    tab.title = new_name.to_owned();
                }
            }
        }
        crate::domain::SplitNode::Split { first, second, .. } => {
            update_tab_titles(first, host_id, old_name, new_name);
            update_tab_titles(second, host_id, old_name, new_name);
        }
    }
}

fn clear_jump_reference(folder: &mut HostFolder, removed_id: u64) {
    for host in &mut folder.hosts {
        if host.jump_host_id == Some(removed_id) {
            host.jump_host_id = None;
        }
    }
    for child in &mut folder.children {
        clear_jump_reference(child, removed_id);
    }
}

fn valid_jump_host_id(
    folders: &[HostFolder],
    jump_host_id: Option<u64>,
    host_id: u64,
) -> Option<u64> {
    jump_host_id.filter(|id| {
        *id != host_id
            && find_host(folders, *id).is_some_and(|jump| {
                jump.backend == ConnectionBackend::Ssh && jump.jump_host_id.is_none()
            })
    })
}

fn valid_bastion_id(
    folders: &[HostFolder],
    bastion_id: Option<u64>,
    host_id: u64,
) -> Option<u64> {
    bastion_id.filter(|id| {
        *id != host_id
            && find_host(folders, *id).is_some_and(|bastion| {
                bastion.backend == ConnectionBackend::Ssh
                    && bastion.bastion_kind.is_enabled()
                    && bastion.bastion_id.is_none()
            })
    })
}

fn count_bastion_references(folders: &[HostFolder], bastion_id: u64) -> usize {
    folders
        .iter()
        .map(|folder| {
            folder
                .hosts
                .iter()
                .filter(|host| host.bastion_id == Some(bastion_id))
                .count()
                + count_bastion_references(&folder.children, bastion_id)
        })
        .sum()
}

fn bastion_references_outside(folders: &[HostFolder], removed: &HashSet<u64>) -> usize {
    folders
        .iter()
        .map(|folder| {
            folder
                .hosts
                .iter()
                .filter(|host| {
                    !removed.contains(&host.id)
                        && host
                            .bastion_id
                            .is_some_and(|bastion_id| removed.contains(&bastion_id))
                })
                .count()
                + bastion_references_outside(&folder.children, removed)
        })
        .sum()
}

fn max_folder_id(folders: &[HostFolder]) -> u64 {
    folders
        .iter()
        .map(|folder| folder.id.max(max_folder_id(&folder.children)))
        .max()
        .unwrap_or(100)
}

fn collect_folder_host_ids(folder: &HostFolder, output: &mut Vec<u64>) {
    output.extend(folder.hosts.iter().map(|host| host.id));
    for child in &folder.children {
        collect_folder_host_ids(child, output);
    }
}

fn first_host_id(folders: &[HostFolder]) -> Option<u64> {
    for folder in folders {
        if let Some(host) = folder.hosts.first() {
            return Some(host.id);
        }
        if let Some(host_id) = first_host_id(&folder.children) {
            return Some(host_id);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_draft(backend: ConnectionBackend) -> HostDraft {
        HostDraft {
            name: "Host".to_owned(),
            backend,
            ip: "10.0.0.2".to_owned(),
            port: "22".to_owned(),
            user: "root".to_owned(),
            auth: AuthKind::Password,
            secret: "secret".to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn rdp_draft_forces_password_authentication() {
        let draft = HostDraft {
            backend: ConnectionBackend::Rdp,
            port: "3390".to_owned(),
            user: "Administrator".to_owned(),
            auth: AuthKind::Key,
            key_source: KeySource::Managed,
            key_id: Some(7),
            jump_host_id: Some(5),
            ..base_draft(ConnectionBackend::Rdp)
        };
        let host = host_from_draft(&draft, 1, 1, None).unwrap();
        assert_eq!(host.address(), "rdp:Administrator@10.0.0.2:3390");
        assert_eq!(host.auth, AuthKind::Password);
        assert_eq!(host.key_id, None);
        assert_eq!(host.jump_host_id, None);
        assert_eq!(host.secret, "secret");
    }

    #[test]
    fn wsl_draft_clears_transport_fields() {
        let draft = HostDraft {
            backend: ConnectionBackend::LocalWsl,
            ip: String::new(),
            wsl_distro: "Ubuntu-24.04".to_owned(),
            ..base_draft(ConnectionBackend::LocalWsl)
        };
        let host = host_from_draft(&draft, 1, 1, None).unwrap();
        assert_eq!(host.port, 0);
        assert_eq!(host.keep_alive, 0);
        assert!(host.user.is_empty());
        assert!(host.secret.is_empty());
        assert_eq!(host.gateway, "direct");
        assert_eq!(host.wsl_distro.as_deref(), Some("Ubuntu-24.04"));
    }

    #[test]
    fn editing_keeps_existing_numeric_fields_when_input_is_invalid() {
        let draft = base_draft(ConnectionBackend::Ssh);
        let mut existing = host_from_draft(&draft, 1, 1, None).unwrap();
        existing.port = 2222;
        existing.keep_alive = 45;
        existing.rdp_mode = crate::domain::RdpConnectionMode::Compatibility;
        let edited = HostDraft {
            port: "not-a-port".to_owned(),
            keep_alive: "not-a-number".to_owned(),
            ..draft
        };
        let updated = host_from_draft(&edited, 1, 1, Some(&existing)).unwrap();
        assert_eq!(updated.port, 2222);
        assert_eq!(updated.keep_alive, 45);
        assert_eq!(
            updated.rdp_mode,
            crate::domain::RdpConnectionMode::Compatibility
        );
    }

    #[test]
    fn jump_host_must_be_a_direct_ssh_host() {
        let ssh = host_from_draft(&base_draft(ConnectionBackend::Ssh), 2, 1, None).unwrap();
        let mut chained = host_from_draft(&base_draft(ConnectionBackend::Ssh), 3, 1, None).unwrap();
        chained.jump_host_id = Some(2);
        let rdp = host_from_draft(&base_draft(ConnectionBackend::Rdp), 4, 1, None).unwrap();
        let mut folder = HostFolder::new(1, "folder");
        folder.hosts = vec![ssh, chained, rdp];
        let folders = [folder];

        assert_eq!(valid_jump_host_id(&folders, Some(2), 1), Some(2));
        assert_eq!(valid_jump_host_id(&folders, Some(1), 1), None);
        assert_eq!(valid_jump_host_id(&folders, Some(3), 1), None);
        assert_eq!(valid_jump_host_id(&folders, Some(4), 1), None);
        assert_eq!(valid_jump_host_id(&folders, Some(99), 1), None);
    }

    #[test]
    fn bastion_target_forces_password_and_keeps_target_secret() {
        let draft = HostDraft {
            backend: ConnectionBackend::Ssh,
            user: "ops".to_owned(),
            auth: AuthKind::Key,
            key_source: KeySource::Managed,
            key_id: Some(9),
            secret: "target-pass".to_owned(),
            bastion_id: Some(3),
            bastion_kind: BastionKind::Disabled,
            asset_selector: " 10.0.0.9 ".to_owned(),
            ..base_draft(ConnectionBackend::Ssh)
        };
        let host = host_from_draft(&draft, 1, 1, None).unwrap();
        assert_eq!(host.auth, AuthKind::Password);
        assert_eq!(host.key_id, None);
        assert_eq!(host.secret, "target-pass");
        assert_eq!(host.bastion_id, Some(3));
        assert_eq!(host.asset_selector, "10.0.0.9");
        assert_eq!(host.jump_host_id, None);
        assert_eq!(host.bastion_kind, BastionKind::Disabled);
    }

    #[test]
    fn bastion_target_requires_user_and_valid_pattern() {
        let missing_user = HostDraft {
            bastion_id: Some(3),
            user: String::new(),
            ..base_draft(ConnectionBackend::Ssh)
        };
        assert!(host_from_draft(&missing_user, 1, 1, None).is_err());

        let invalid_pattern = HostDraft {
            bastion_id: Some(3),
            ready_pattern: "[".to_owned(),
            ..base_draft(ConnectionBackend::Ssh)
        };
        assert!(host_from_draft(&invalid_pattern, 1, 1, None).is_err());

        let nested = HostDraft {
            bastion_id: Some(3),
            bastion_kind: BastionKind::Sangfor,
            ..base_draft(ConnectionBackend::Ssh)
        };
        assert!(host_from_draft(&nested, 1, 1, None).is_err());
    }

    #[test]
    fn valid_bastion_reference_requires_enabled_direct_ssh_host() {
        let bastion =
            host_from_draft(&base_draft(ConnectionBackend::Ssh), 2, 1, None).unwrap();
        let mut enabled = bastion.clone();
        enabled.bastion_kind = BastionKind::Sangfor;
        let disabled = bastion.clone();
        let mut nested = bastion.clone();
        nested.id = 5;
        nested.bastion_id = Some(2);
        let rdp = host_from_draft(&base_draft(ConnectionBackend::Rdp), 6, 1, None).unwrap();
        let mut folder = HostFolder::new(1, "folder");
        folder.hosts = vec![enabled, disabled, nested, rdp];
        let folders = [folder];

        assert_eq!(valid_bastion_id(&folders, Some(2), 1), Some(2));
        assert_eq!(valid_bastion_id(&folders, Some(2), 2), None);
        assert_eq!(valid_bastion_id(&folders, Some(3), 1), None);
        assert_eq!(valid_bastion_id(&folders, Some(5), 1), None);
        assert_eq!(valid_bastion_id(&folders, Some(6), 1), None);
        assert_eq!(valid_bastion_id(&folders, Some(99), 1), None);
    }

    #[test]
    fn bastion_reference_counts_include_nested_folders() {
        let mut outer = HostFolder::new(1, "outer");
        let mut bastion = host_from_draft(&base_draft(ConnectionBackend::Ssh), 2, 1, None).unwrap();
        bastion.bastion_kind = BastionKind::Sangfor;
        outer.hosts.push(bastion);
        let mut child = HostFolder::new(3, "child");
        child.parent_id = Some(1);
        let mut target_a =
            host_from_draft(&base_draft(ConnectionBackend::Ssh), 4, 3, None).unwrap();
        target_a.bastion_id = Some(2);
        target_a.folder_id = 3;
        let mut target_b =
            host_from_draft(&base_draft(ConnectionBackend::Ssh), 5, 3, None).unwrap();
        target_b.bastion_id = Some(2);
        target_b.folder_id = 3;
        child.hosts = vec![target_a, target_b];
        outer.children = vec![child];
        let folders = vec![outer];

        assert_eq!(count_bastion_references(&folders, 2), 2);
        let removed = HashSet::from([2_u64, 4, 5]);
        assert_eq!(bastion_references_outside(&folders, &removed), 0);
        let removed = HashSet::from([2_u64]);
        assert_eq!(bastion_references_outside(&folders, &removed), 2);
    }

    #[test]
    fn managed_key_authentication_does_not_persist_a_secret() {
        let draft = HostDraft {
            auth: AuthKind::Key,
            key_source: KeySource::Managed,
            key_id: Some(3),
            ..base_draft(ConnectionBackend::Ssh)
        };
        let host = host_from_draft(&draft, 1, 1, None).unwrap();
        assert!(host.secret.is_empty());
        assert_eq!(host.key_id, Some(3));
    }
}
