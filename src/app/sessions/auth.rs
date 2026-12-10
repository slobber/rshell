use crate::app::ShellCoreApp;
use crate::domain::{find_host, ConnectionBackend, Host, KeySource};
use crate::ssh::{JumpConnection, SshAuthMaterial};

impl ShellCoreApp {
    pub fn resolve_ssh_jump(&self, host: &Host) -> Result<Option<JumpConnection>, String> {
        let Some(jump_id) = host.jump_host_id.filter(|id| *id != host.id) else {
            return Ok(None);
        };
        let Some(jump) = find_host(&self.hosts, jump_id).cloned() else {
            return Err("The configured jump host no longer exists".to_owned());
        };
        if jump.backend != ConnectionBackend::Ssh {
            return Err("The configured jump host is not an SSH host".to_owned());
        }
        if jump.jump_host_id.is_some() {
            return Err("Jump hosts cannot chain through another jump host".to_owned());
        }
        let auth = self
            .resolve_ssh_auth(&jump)
            .map_err(|error| format!("Jump host {}: {error}", jump.name))?;
        Ok(Some(JumpConnection { host: jump, auth }))
    }

    pub fn resolve_ssh_auth(&self, host: &Host) -> Result<SshAuthMaterial, String> {
        if host.credentials_unavailable {
            return Err("Stored credentials are unavailable; edit the host first".to_owned());
        }
        if host.user.trim().is_empty() {
            return Err("Username is required".to_owned());
        }
        match host.auth {
            crate::domain::AuthKind::Password => {
                if host.secret.is_empty() {
                    Err("Password is required".to_owned())
                } else {
                    Ok(SshAuthMaterial::Password(host.secret.clone()))
                }
            }
            crate::domain::AuthKind::Agent => Ok(SshAuthMaterial::Agent),
            crate::domain::AuthKind::Key => {
                if host.key_source == KeySource::Managed {
                    let key_id = host
                        .key_id
                        .ok_or_else(|| "No managed private key is selected".to_owned())?;
                    let storage = self
                        .storage
                        .as_ref()
                        .ok_or_else(|| "Local database is unavailable".to_owned())?;
                    let cipher = self
                        .cipher
                        .as_ref()
                        .ok_or_else(|| "RShell must be unlocked to use managed keys".to_owned())?;
                    let pem = storage.load_saved_key(cipher, key_id)?;
                    Ok(SshAuthMaterial::PrivateKey(pem))
                } else {
                    let path = crate::local_fs::resolve(&host.secret);
                    let pem = std::fs::read_to_string(&path).map_err(|error| {
                        format!("Could not read private key {}: {error}", path.display())
                    })?;
                    Ok(SshAuthMaterial::PrivateKey(pem))
                }
            }
        }
    }
}
