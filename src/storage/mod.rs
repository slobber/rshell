use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Clone, Debug, Default)]
pub struct SecurityRecord {
    pub password_salt: Option<Vec<u8>>,
    pub password_wrap: Option<Vec<u8>>,
    pub keyring_wrap: Option<Vec<u8>>,
    pub remember_until: Option<DateTime<Utc>>,
}

impl SecurityRecord {
    pub fn has_password(&self) -> bool {
        self.password_salt.is_some() && self.password_wrap.is_some()
    }
}

mod history;
mod hosts;
mod keys;
mod known_hosts;
mod recent;
mod session_logs;
mod tunnels;

pub use history::{CommandHistoryEntry, CommandHistoryRecord};
pub use session_logs::{
    append_lines as append_session_log_lines, ensure_schema as ensure_session_log_schema,
    search as search_session_logs, SessionLogEntry, SessionLogRecord,
};

#[derive(Clone, Debug)]
pub struct SavedKeySummary {
    pub id: u64,
    pub name: String,
    pub fingerprint: String,
    pub created_at: DateTime<Utc>,
}

pub struct Persistence {
    pub path: PathBuf,
    conn: Connection,
}

impl Persistence {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        let conn = Connection::open(&path)
            .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(3))
            .map_err(|error| error.to_string())?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(|error| error.to_string())?;

        let mut persistence = Self { path, conn };
        persistence.migrate()?;
        persistence.ensure_security_row()?;
        persistence.secure_file_permissions()?;
        Ok(persistence)
    }

    fn migrate(&mut self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS app_security (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    password_salt BLOB,
                    password_wrap BLOB,
                    keyring_wrap BLOB,
                    remember_until INTEGER,
                    updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS host_folders (
                    id INTEGER PRIMARY KEY,
                    parent_id INTEGER REFERENCES host_folders(id) ON DELETE CASCADE,
                    name TEXT NOT NULL,
                    subtitle TEXT NOT NULL DEFAULT '',
                    expanded INTEGER NOT NULL DEFAULT 1,
                    sort_order INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE TABLE IF NOT EXISTS hosts (
                    id INTEGER PRIMARY KEY,
                    folder_id INTEGER NOT NULL REFERENCES host_folders(id) ON DELETE CASCADE,
                    name TEXT NOT NULL,
                    ip TEXT NOT NULL,
                    port INTEGER NOT NULL,
                    auth_type TEXT NOT NULL,
                    username_enc BLOB,
                    secret_enc BLOB,
                    gateway TEXT NOT NULL DEFAULT '',
                    jump_host_id INTEGER,
                    bastion_kind TEXT NOT NULL DEFAULT 'disabled',
                    bastion_id INTEGER,
                    asset_selector TEXT NOT NULL DEFAULT '',
                    ready_pattern TEXT NOT NULL DEFAULT '',
                    environment TEXT NOT NULL DEFAULT '',
                    note TEXT NOT NULL DEFAULT '',
                    startup_command TEXT NOT NULL DEFAULT '',
                    env_vars TEXT NOT NULL DEFAULT '',
                    color TEXT,
                    keep_alive INTEGER NOT NULL DEFAULT 30,
                    backend_type TEXT NOT NULL DEFAULT 'ssh',
                    wsl_distro TEXT,
                    key_source TEXT NOT NULL DEFAULT 'filesystem',
                    key_id INTEGER,
                    os_kind TEXT NOT NULL DEFAULT 'unknown',
                    rdp_mode INTEGER,
                    sort_order INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE INDEX IF NOT EXISTS idx_hosts_folder ON hosts(folder_id);
                 CREATE TABLE IF NOT EXISTS saved_keys (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL,
                    fingerprint TEXT NOT NULL DEFAULT '',
                    private_key_enc BLOB NOT NULL,
                    created_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS known_hosts (
                    host_key TEXT PRIMARY KEY,
                    fingerprint TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS command_history (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    session_uid TEXT NOT NULL,
                    host_ip TEXT NOT NULL,
                    username TEXT NOT NULL,
                    cwd TEXT NOT NULL,
                    command_enc BLOB NOT NULL,
                    created_at INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS idx_command_history_session
                    ON command_history(session_uid, id);
                 CREATE INDEX IF NOT EXISTS idx_command_history_context
                    ON command_history(host_ip, username, cwd, id);
                 CREATE TABLE IF NOT EXISTS session_logs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    session_uid TEXT NOT NULL,
                    host_name TEXT NOT NULL,
                    host_ip TEXT NOT NULL,
                    username TEXT NOT NULL,
                    content TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS idx_session_logs_created
                    ON session_logs(created_at);
                 CREATE INDEX IF NOT EXISTS idx_session_logs_host
                    ON session_logs(host_ip, created_at);
                 CREATE TABLE IF NOT EXISTS recent_hosts (
                    host_id INTEGER PRIMARY KEY,
                    opened_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS tunnel_profiles (
                    id INTEGER PRIMARY KEY,
                    host_id INTEGER NOT NULL,
                    mode TEXT NOT NULL,
                    bind_address TEXT NOT NULL,
                    bind_port INTEGER NOT NULL,
                    target_host TEXT NOT NULL DEFAULT '',
                    target_port INTEGER NOT NULL DEFAULT 0,
                    auto_start INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE INDEX IF NOT EXISTS idx_tunnel_profiles_host
                    ON tunnel_profiles(host_id);
                 CREATE INDEX IF NOT EXISTS idx_recent_hosts_opened
                    ON recent_hosts(opened_at);
                 CREATE TABLE IF NOT EXISTS app_settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                 );
                 PRAGMA user_version = 1;",
            )
            .map_err(|error| error.to_string())?;
        self.ensure_column("hosts", "backend_type", "TEXT NOT NULL DEFAULT 'ssh'")?;
        self.ensure_column("hosts", "wsl_distro", "TEXT")?;
        self.ensure_column("hosts", "key_source", "TEXT NOT NULL DEFAULT 'filesystem'")?;
        self.ensure_column("hosts", "key_id", "INTEGER")?;
        self.ensure_column("hosts", "os_kind", "TEXT NOT NULL DEFAULT 'unknown'")?;
        self.ensure_column("hosts", "rdp_mode", "INTEGER")?;
        self.ensure_column("hosts", "color", "TEXT")?;
        self.ensure_column("hosts", "note", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("hosts", "startup_command", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("hosts", "env_vars", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("hosts", "bastion_kind", "TEXT NOT NULL DEFAULT 'disabled'")?;
        self.ensure_column("hosts", "bastion_id", "INTEGER")?;
        self.ensure_column("hosts", "asset_selector", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("hosts", "ready_pattern", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("hosts", "jump_host_id", "INTEGER")?;
        self.conn
            .execute_batch("PRAGMA user_version = 6;")
            .map_err(|error| error.to_string())
    }

    fn ensure_column(&self, table: &str, column: &str, definition: &str) -> Result<(), String> {
        let mut statement = self
            .conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|error| error.to_string())?;
        let columns = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| error.to_string())?;
        let mut exists = false;
        for name in columns {
            if name.map_err(|error| error.to_string())? == column {
                exists = true;
                break;
            }
        }
        drop(statement);
        if !exists {
            self.conn
                .execute(
                    &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                    [],
                )
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn ensure_security_row(&self) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO app_security
                    (id, password_salt, password_wrap, keyring_wrap, remember_until, updated_at)
                 VALUES (1, NULL, NULL, NULL, NULL, ?1)",
                params![Utc::now().timestamp()],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    #[cfg(unix)]
    fn secure_file_permissions(&self) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let permissions = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&self.path, permissions)
            .map_err(|error| format!("Could not secure database permissions: {error}"))
    }

    #[cfg(not(unix))]
    fn secure_file_permissions(&self) -> Result<(), String> {
        Ok(())
    }

    pub fn load_security(&self) -> Result<SecurityRecord, String> {
        self.conn
            .query_row(
                "SELECT password_salt, password_wrap, keyring_wrap, remember_until
                 FROM app_security WHERE id = 1",
                [],
                |row| {
                    let remember_until: Option<i64> = row.get(3)?;
                    Ok(SecurityRecord {
                        password_salt: row.get(0)?,
                        password_wrap: row.get(1)?,
                        keyring_wrap: row.get(2)?,
                        remember_until: remember_until
                            .and_then(|timestamp| Utc.timestamp_opt(timestamp, 0).single()),
                    })
                },
            )
            .optional()
            .map_err(|error| error.to_string())
            .map(Option::unwrap_or_default)
    }

    pub fn save_security(&mut self, record: &SecurityRecord) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE app_security SET
                    password_salt = ?1,
                    password_wrap = ?2,
                    keyring_wrap = ?3,
                    remember_until = ?4,
                    updated_at = ?5
                 WHERE id = 1",
                params![
                    record.password_salt,
                    record.password_wrap,
                    record.keyring_wrap,
                    record.remember_until.map(|value| value.timestamp()),
                    Utc::now().timestamp()
                ],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<HashMap<String, String>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT key, value FROM app_settings")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?;
        let mut settings = HashMap::new();
        for row in rows {
            let (key, value) = row.map_err(|error| error.to_string())?;
            settings.insert(key, value);
        }
        Ok(settings)
    }

    pub fn save_settings(&mut self, settings: &HashMap<String, String>) -> Result<(), String> {
        let transaction = self.conn.transaction().map_err(|error| error.to_string())?;
        for (key, value) in settings {
            transaction
                .execute(
                    "INSERT INTO app_settings(key, value) VALUES(?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )
                .map_err(|error| error.to_string())?;
        }
        transaction.commit().map_err(|error| error.to_string())
    }

    pub fn append_session_log_lines(&mut self, records: &[SessionLogRecord]) -> Result<(), String> {
        session_logs::append_lines(&mut self.conn, records)
    }

    pub fn search_session_logs(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SessionLogEntry>, String> {
        session_logs::search(&self.conn, query, limit)
    }

    pub fn clear_session_logs(&mut self) -> Result<(), String> {
        session_logs::clear(&mut self.conn)
    }

    pub fn delete_session_logs_before(&mut self, cutoff: i64) -> Result<usize, String> {
        session_logs::delete_before(&mut self.conn, cutoff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        AuthKind, ConnectionBackend, Host, HostFolder, HostStatus, KeySource, RdpConnectionMode,
        TunnelKind, TunnelProfile,
    };
    use crate::security::DataCipher;

    #[test]
    fn sensitive_host_fields_are_not_stored_as_plaintext_utf8() {
        let unique = format!(
            "rshell-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let cipher = DataCipher::new([3u8; 32]);
        let mut folder = HostFolder::new(1, "folder");
        folder.hosts.push(Host {
            id: 2,
            folder_id: 1,
            name: "visible-host-name".to_owned(),
            ip: "10.0.0.2".to_owned(),
            port: 22,
            user: "secret-user-value".to_owned(),
            auth: AuthKind::Password,
            key_source: KeySource::FileSystem,
            key_id: None,
            secret: "secret-password-value".to_owned(),
            gateway: "direct".to_owned(),
            jump_host_id: Some(7),
            bastion_kind: crate::domain::BastionKind::Sangfor,
            bastion_id: None,
            asset_selector: "10.0.0.2".to_owned(),
            ready_pattern: "^root@.*# $".to_owned(),
            environment: "TEST".to_owned(),
            note: "production database\nrestart carefully".to_owned(),
            startup_command: "cd /srv && tmux attach".to_owned(),
            env_vars: "EDITOR=vim\nTZ=UTC".to_owned(),
            color: Some([255, 0, 128]),
            keep_alive: 30,
            backend: ConnectionBackend::Ssh,
            os: crate::domain::HostOs::Ubuntu,
            wsl_distro: None,
            status: HostStatus::Offline,
            latency_ms: None,
            rdp_mode: RdpConnectionMode::Auto,
            credentials_unavailable: false,
        });
        {
            let mut persistence = Persistence::open(&path).unwrap();
            persistence.save_host_tree(&[folder], &cipher).unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        let as_text = String::from_utf8_lossy(&bytes);
        assert!(as_text.contains("visible-host-name"));
        assert!(as_text.contains("10.0.0.2"));
        assert!(!as_text.contains("secret-user-value"));
        assert!(!as_text.contains("secret-password-value"));
        let persistence = Persistence::open(&path).unwrap();
        let loaded = persistence.load_host_tree(&cipher).unwrap();
        assert_eq!(loaded[0].hosts[0].user, "secret-user-value");
        assert_eq!(loaded[0].hosts[0].secret, "secret-password-value");
        assert_eq!(loaded[0].hosts[0].os, crate::domain::HostOs::Ubuntu);
        assert_eq!(
            loaded[0].hosts[0].note,
            "production database\nrestart carefully"
        );
        assert_eq!(loaded[0].hosts[0].color, Some([255, 0, 128]));
        assert_eq!(loaded[0].hosts[0].jump_host_id, Some(7));
        assert_eq!(loaded[0].hosts[0].startup_command, "cd /srv && tmux attach");
        assert_eq!(loaded[0].hosts[0].env_vars, "EDITOR=vim\nTZ=UTC");
        assert_eq!(
            loaded[0].hosts[0].bastion_kind,
            crate::domain::BastionKind::Sangfor
        );
        assert_eq!(loaded[0].hosts[0].asset_selector, "10.0.0.2");
        assert_eq!(loaded[0].hosts[0].ready_pattern, "^root@.*# $");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn nested_folder_and_host_order_survives_reload() {
        fn host(id: u64, folder_id: u64, name: &str) -> Host {
            Host {
                id,
                folder_id,
                name: name.to_owned(),
                ip: "10.0.0.2".to_owned(),
                port: 22,
                user: String::new(),
                auth: AuthKind::Password,
                key_source: KeySource::FileSystem,
                key_id: None,
                secret: String::new(),
                gateway: String::new(),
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
                os: crate::domain::HostOs::Linux,
                wsl_distro: None,
                status: HostStatus::Offline,
                latency_ms: None,
                rdp_mode: RdpConnectionMode::Auto,
                credentials_unavailable: false,
            }
        }

        let unique = format!(
            "rshell-order-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let cipher = DataCipher::new([5u8; 32]);
        let mut root = HostFolder::new(1, "root");
        root.hosts.push(host(5, 1, "host-b"));
        root.hosts.push(host(4, 1, "host-a"));
        let mut second = HostFolder::new(3, "second");
        second.parent_id = Some(1);
        let mut first = HostFolder::new(2, "first");
        first.parent_id = Some(1);
        root.children = vec![second, first];
        {
            let mut persistence = Persistence::open(&path).unwrap();
            persistence.save_host_tree(&[root], &cipher).unwrap();
        }
        let persistence = Persistence::open(&path).unwrap();
        let loaded = persistence.load_host_tree(&cipher).unwrap();
        assert_eq!(
            loaded[0]
                .hosts
                .iter()
                .map(|host| host.id)
                .collect::<Vec<_>>(),
            vec![5, 4]
        );
        assert_eq!(
            loaded[0]
                .children
                .iter()
                .map(|folder| folder.title.as_str())
                .collect::<Vec<_>>(),
            vec!["second", "first"]
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn loading_clears_invalid_bastion_references() {
        fn host(id: u64, name: &str) -> Host {
            Host {
                id,
                folder_id: 1,
                name: name.to_owned(),
                ip: format!("10.0.0.{id}"),
                port: 22,
                user: "root".to_owned(),
                auth: AuthKind::Password,
                key_source: KeySource::FileSystem,
                key_id: None,
                secret: String::new(),
                gateway: String::new(),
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
                os: crate::domain::HostOs::Linux,
                wsl_distro: None,
                status: HostStatus::Offline,
                latency_ms: None,
                rdp_mode: RdpConnectionMode::Auto,
                credentials_unavailable: false,
            }
        }

        let unique = format!(
            "rshell-bastion-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let cipher = DataCipher::new([9u8; 32]);
        let mut folder = HostFolder::new(1, "root");
        let mut bastion = host(2, "bastion");
        bastion.bastion_kind = crate::domain::BastionKind::Sangfor;
        let mut target = host(3, "target");
        target.bastion_id = Some(2);
        let mut dangling = host(4, "dangling");
        dangling.bastion_id = Some(99);
        let mut nested = host(5, "nested");
        nested.bastion_kind = crate::domain::BastionKind::Manual;
        nested.bastion_id = Some(2);
        folder.hosts = vec![bastion, target, dangling, nested];
        {
            let mut persistence = Persistence::open(&path).unwrap();
            persistence.save_host_tree(&[folder], &cipher).unwrap();
        }
        let persistence = Persistence::open(&path).unwrap();
        let loaded = persistence.load_host_tree(&cipher).unwrap();
        let hosts = &loaded[0].hosts;
        assert_eq!(
            hosts.iter().find(|host| host.id == 2).unwrap().bastion_kind,
            crate::domain::BastionKind::Sangfor
        );
        assert_eq!(
            hosts.iter().find(|host| host.id == 3).unwrap().bastion_id,
            Some(2)
        );
        assert_eq!(
            hosts.iter().find(|host| host.id == 4).unwrap().bastion_id,
            None
        );
        let nested = hosts.iter().find(|host| host.id == 5).unwrap();
        assert_eq!(nested.bastion_id, Some(2));
        assert_eq!(nested.bastion_kind, crate::domain::BastionKind::Disabled);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn rdp_host_credentials_and_mode_round_trip() {
        let unique = format!(
            "rshell-rdp-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let cipher = DataCipher::new([4u8; 32]);
        let mut folder = HostFolder::new(1, "folder");
        folder.hosts.push(Host {
            id: 2,
            folder_id: 1,
            name: "rdp-host".to_owned(),
            ip: "10.0.0.9".to_owned(),
            port: 3389,
            user: "Administrator".to_owned(),
            auth: AuthKind::Password,
            key_source: KeySource::FileSystem,
            key_id: None,
            secret: "saved-rdp-password".to_owned(),
            gateway: String::new(),
            jump_host_id: None,
            bastion_kind: crate::domain::BastionKind::Disabled,
            bastion_id: None,
            asset_selector: String::new(),
            ready_pattern: String::new(),
            environment: "TEST".to_owned(),
            note: String::new(),
            startup_command: String::new(),
            env_vars: String::new(),
            color: None,
            keep_alive: 30,
            backend: ConnectionBackend::Rdp,
            os: crate::domain::HostOs::Windows,
            wsl_distro: None,
            status: HostStatus::Offline,
            latency_ms: None,
            rdp_mode: RdpConnectionMode::Compatibility,
            credentials_unavailable: false,
        });
        {
            let mut persistence = Persistence::open(&path).unwrap();
            persistence.save_host_tree(&[folder], &cipher).unwrap();
        }
        let persistence = Persistence::open(&path).unwrap();
        let loaded = persistence.load_host_tree(&cipher).unwrap();
        let host = &loaded[0].hosts[0];
        assert_eq!(host.backend, ConnectionBackend::Rdp);
        assert_eq!(host.auth, AuthKind::Password);
        assert_eq!(host.secret, "saved-rdp-password");
        assert_eq!(host.rdp_mode, RdpConnectionMode::Compatibility);
        assert!(!host.credentials_unavailable);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn managed_private_keys_are_encrypted_and_listed() {
        let unique = format!(
            "rshell-key-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let cipher = DataCipher::new([5u8; 32]);
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nsecret-key-material\n-----END OPENSSH PRIVATE KEY-----";
        let mut persistence = Persistence::open(&path).unwrap();
        let id = persistence
            .add_saved_key(&cipher, "deploy key", pem)
            .unwrap();
        let keys = persistence.list_saved_keys().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].id, id);
        assert_eq!(keys[0].name, "deploy key");
        let bytes = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("secret-key-material"));
        persistence.delete_saved_key(id).unwrap();
        assert!(persistence.list_saved_keys().unwrap().is_empty());
        drop(persistence);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn tunnel_profiles_round_trip_and_cleanup_by_host() {
        let unique = format!(
            "rshell-tunnel-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let mut persistence = Persistence::open(&path).unwrap();
        persistence
            .save_tunnel_profile(&TunnelProfile {
                id: 3,
                host_id: 7,
                kind: TunnelKind::Dynamic,
                bind_address: "127.0.0.1".to_owned(),
                bind_port: 1080,
                target_host: String::new(),
                target_port: 0,
                auto_start: true,
            })
            .unwrap();
        persistence
            .save_tunnel_profile(&TunnelProfile {
                id: 4,
                host_id: 7,
                kind: TunnelKind::Local,
                bind_address: "127.0.0.1".to_owned(),
                bind_port: 8080,
                target_host: "10.0.0.2".to_owned(),
                target_port: 80,
                auto_start: false,
            })
            .unwrap();

        let profiles = persistence.load_tunnel_profiles().unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].kind, TunnelKind::Dynamic);
        assert!(profiles[0].auto_start);
        assert_eq!(profiles[1].display_name(), "L 127.0.0.1:8080 → 10.0.0.2:80");

        persistence.delete_tunnel_profile(4).unwrap();
        persistence.delete_tunnel_profiles_for_host(7).unwrap();
        assert!(persistence.load_tunnel_profiles().unwrap().is_empty());
        drop(persistence);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
