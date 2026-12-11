use std::collections::HashSet;
use std::path::PathBuf;

use crate::domain::{
    find_folder_mut, find_host, flatten_folders, next_host_id, AuthKind, ConnectionBackend, Host,
    HostFolder, HostOs, HostStatus, KeySource,
};

use super::{ShellCoreApp, TreeItem};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedHost {
    pub name: String,
    pub ip: String,
    pub port: u16,
    pub user: String,
    pub key_path: Option<String>,
}

impl ShellCoreApp {
    pub fn import_ssh_config(&mut self) {
        let path = crate::config::home_dir().join(".ssh").join("config");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.toast(format!("{}: {error}", self.t("import_nothing_found")));
                return;
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        let hosts = parse_ssh_config(&text);
        self.import_hosts(hosts);
    }

    pub fn import_xshell_files(&mut self, paths: Vec<PathBuf>) {
        let mut imported = Vec::new();
        for path in paths {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let text = decode_session_file(&bytes);
            let fallback_name = path
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Xshell session");
            if let Some(host) = parse_xshell_session(&text, fallback_name) {
                imported.push(host);
            }
        }
        if imported.iter().any(|host| host.key_path.is_none()) {
            self.log(
                crate::domain::LogLevel::Warning,
                "Xshell passwords are encrypted and were not imported; edit imported hosts to configure credentials."
                    .to_owned(),
            );
        }
        self.import_hosts(imported);
    }

    fn import_hosts(&mut self, imported: Vec<ImportedHost>) {
        if imported.is_empty() {
            self.toast(self.t("import_nothing_found"));
            return;
        }
        let folder_id = self.import_target_folder();
        let mut existing = HashSet::new();
        collect_existing_keys(&self.hosts, &mut existing);
        let mut imported_count = 0;
        let mut skipped = 0;
        for item in imported {
            let key = (item.ip.to_lowercase(), item.port, item.user.to_lowercase());
            if !existing.insert(key) {
                skipped += 1;
                continue;
            }
            let id = next_host_id(&self.hosts);
            let (auth, secret) = match item.key_path {
                Some(path) => (AuthKind::Key, path),
                None => (AuthKind::Agent, String::new()),
            };
            let name = if item.name.trim().is_empty() {
                item.ip.clone()
            } else {
                item.name
            };
            let host = Host {
                id,
                folder_id,
                name,
                ip: item.ip,
                port: item.port,
                user: item.user,
                auth,
                key_source: KeySource::FileSystem,
                key_id: None,
                secret,
                gateway: "direct".to_owned(),
                jump_host_id: None,
                bastion_kind: crate::domain::BastionKind::Disabled,
                bastion_id: None,
                asset_selector: String::new(),
                ready_pattern: String::new(),
                environment: String::new(),
                note: String::new(),
                startup_command: String::new(),
                env_vars: String::new(),
                color: None,
                keep_alive: 30,
                backend: ConnectionBackend::Ssh,
                os: HostOs::Unknown,
                wsl_distro: None,
                status: HostStatus::Offline,
                latency_ms: None,
                rdp_mode: Default::default(),
                credentials_unavailable: false,
            };
            if let Some(folder) = find_folder_mut(&mut self.hosts, folder_id) {
                folder.hosts.push(host);
                imported_count += 1;
            }
        }
        if imported_count > 0 {
            self.persist_hosts();
        }
        self.log(
            crate::domain::LogLevel::Info,
            format!("Imported {imported_count} sessions, skipped {skipped} duplicates."),
        );
        self.toast(format!(
            "{} {imported_count} · {} {skipped}",
            self.t("imported"),
            self.t("skipped_duplicates")
        ));
    }

    fn import_target_folder(&mut self) -> u64 {
        if let Some(item) = self.active_tree_item {
            match item {
                TreeItem::Folder(id) => {
                    if crate::domain::find_folder(&self.hosts, id).is_some() {
                        return id;
                    }
                }
                TreeItem::Host(id) => {
                    if let Some(host) = find_host(&self.hosts, id) {
                        return host.folder_id;
                    }
                }
            }
        }
        if let Some(folder) = self.hosts.first() {
            return folder.id;
        }
        let mut folders = Vec::new();
        flatten_folders(&self.hosts, "", &mut folders);
        let id = folders.iter().map(|(id, _)| *id).max().unwrap_or(0) + 1;
        self.hosts.push(HostFolder::new(id, "Imported"));
        id
    }
}

fn collect_existing_keys(folders: &[HostFolder], out: &mut HashSet<(String, u16, String)>) {
    for folder in folders {
        for host in &folder.hosts {
            out.insert((host.ip.to_lowercase(), host.port, host.user.to_lowercase()));
        }
        collect_existing_keys(&folder.children, out);
    }
}

#[derive(Default)]
struct SshBlock {
    aliases: Vec<String>,
    hostname: Option<String>,
    port: Option<u16>,
    user: Option<String>,
    identity_file: Option<String>,
}

pub fn parse_ssh_config(text: &str) -> Vec<ImportedHost> {
    let mut hosts = Vec::new();
    let mut block: Option<SshBlock> = None;
    let mut ignore = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = split_option(line);
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                if let Some(block) = block.take() {
                    push_ssh_block(block, &mut hosts);
                }
                let aliases = value
                    .split_whitespace()
                    .filter(|alias| {
                        !alias.contains('*') && !alias.contains('?') && !alias.contains('!')
                    })
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                block = Some(SshBlock {
                    aliases,
                    ..Default::default()
                });
                ignore = false;
            }
            "match" => {
                if let Some(block) = block.take() {
                    push_ssh_block(block, &mut hosts);
                }
                ignore = true;
            }
            _ if ignore => {}
            "hostname" => {
                if let Some(block) = block.as_mut() {
                    block.hostname = Some(unquote(value).to_owned());
                }
            }
            "port" => {
                if let Some(block) = block.as_mut() {
                    block.port = value.parse().ok();
                }
            }
            "user" => {
                if let Some(block) = block.as_mut() {
                    block.user = Some(unquote(value).to_owned());
                }
            }
            "identityfile" => {
                if let Some(block) = block.as_mut() {
                    if block.identity_file.is_none() {
                        block.identity_file = Some(unquote(value).to_owned());
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(block) = block.take() {
        push_ssh_block(block, &mut hosts);
    }
    hosts
}

fn push_ssh_block(block: SshBlock, hosts: &mut Vec<ImportedHost>) {
    for alias in block.aliases {
        hosts.push(ImportedHost {
            ip: block.hostname.clone().unwrap_or_else(|| alias.clone()),
            name: alias,
            port: block.port.unwrap_or(22),
            user: block.user.clone().unwrap_or_else(default_user),
            key_path: block.identity_file.clone(),
        });
    }
}

pub fn parse_xshell_session(text: &str, fallback_name: &str) -> Option<ImportedHost> {
    let mut section = String::new();
    let mut host = String::new();
    let mut port = 22_u16;
    let mut user = String::new();
    let mut key_path = None;
    let mut protocol = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        match (section.as_str(), key.as_str()) {
            ("connection", "protocol") => protocol = Some(value.to_ascii_lowercase()),
            ("connection", "host") => host = value.to_owned(),
            ("connection", "port") => port = value.parse().unwrap_or(22),
            ("connection", "username") | ("authentication", "username") => user = value.to_owned(),
            ("authentication", "userkey" | "userkeyfile") if !value.is_empty() => {
                key_path = Some(value.to_owned());
            }
            _ => {}
        }
    }
    if protocol
        .as_deref()
        .is_some_and(|protocol| !protocol.starts_with("ssh"))
    {
        return None;
    }
    if host.trim().is_empty() {
        return None;
    }
    Some(ImportedHost {
        name: fallback_name.to_owned(),
        ip: host,
        port,
        user: if user.trim().is_empty() {
            default_user()
        } else {
            user
        },
        key_path,
    })
}

pub fn decode_session_file(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xff, 0xfe]) {
        decode_utf16_le(&bytes[2..])
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        let (chunks, _) = bytes[2..].as_chunks::<2>();
        let units = chunks
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        String::from_utf8_lossy(&bytes[3..]).into_owned()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    let (chunks, _) = bytes.as_chunks::<2>();
    let units = chunks
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect::<Vec<_>>();
    String::from_utf16_lossy(&units)
}

fn split_option(line: &str) -> (&str, &str) {
    if let Some((key, value)) = line.split_once('=') {
        (key.trim(), value.trim())
    } else if let Some((key, value)) = line.split_once(char::is_whitespace) {
        (key.trim(), value.trim())
    } else {
        (line, "")
    }
}

fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
        })
        .unwrap_or(value)
}

fn default_user() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{decode_session_file, parse_ssh_config, parse_xshell_session};

    #[test]
    fn parses_ssh_config_blocks_and_skips_wildcards() {
        let text = r#"
Host *
    ServerAliveInterval 30

Host prod db-prod
    HostName 10.0.0.8
    User deploy
    Port 2222
    IdentityFile ~/.ssh/id_ed25519

Host bare
"#;
        let hosts = parse_ssh_config(text);
        assert_eq!(hosts.len(), 3);
        assert_eq!(hosts[0].name, "prod");
        assert_eq!(hosts[0].ip, "10.0.0.8");
        assert_eq!(hosts[0].port, 2222);
        assert_eq!(hosts[0].user, "deploy");
        assert_eq!(hosts[0].key_path.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(hosts[1].name, "db-prod");
        assert_eq!(hosts[2].name, "bare");
        assert_eq!(hosts[2].ip, "bare");
        assert_eq!(hosts[2].port, 22);
    }

    #[test]
    fn parses_xshell_session_and_utf16_files() {
        let text =
            "[CONNECTION]\r\nProtocol=SSH\r\nHost=192.168.1.5\r\nPort=2200\r\nUserName=root\r\n";
        let host = parse_xshell_session(text, "prod-web").unwrap();
        assert_eq!(host.name, "prod-web");
        assert_eq!(host.ip, "192.168.1.5");
        assert_eq!(host.port, 2200);
        assert_eq!(host.user, "root");

        let mut utf16 = vec![0xff, 0xfe];
        for unit in "Host=10.0.0.1".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_session_file(&utf16), "Host=10.0.0.1");
    }
}
