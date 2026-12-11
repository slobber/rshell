use rusqlite::params;

use crate::domain::{TunnelKind, TunnelProfile};

use super::Persistence;

impl Persistence {
    pub fn load_tunnel_profiles(&self) -> Result<Vec<TunnelProfile>, String> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, host_id, mode, bind_address, bind_port,
                        target_host, target_port, auto_start
                 FROM tunnel_profiles ORDER BY id",
            )
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(TunnelProfile {
                    id: row.get::<_, i64>(0)? as u64,
                    host_id: row.get::<_, i64>(1)? as u64,
                    kind: TunnelKind::parse(&row.get::<_, String>(2)?),
                    bind_address: row.get(3)?,
                    bind_port: row.get::<_, i64>(4)? as u16,
                    target_host: row.get(5)?,
                    target_port: row.get::<_, i64>(6)? as u16,
                    auto_start: row.get::<_, i64>(7)? != 0,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn save_tunnel_profile(&mut self, profile: &TunnelProfile) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO tunnel_profiles
                    (id, host_id, mode, bind_address, bind_port,
                     target_host, target_port, auto_start)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                    host_id = excluded.host_id,
                    mode = excluded.mode,
                    bind_address = excluded.bind_address,
                    bind_port = excluded.bind_port,
                    target_host = excluded.target_host,
                    target_port = excluded.target_port,
                    auto_start = excluded.auto_start",
                params![
                    profile.id as i64,
                    profile.host_id as i64,
                    profile.kind.as_str(),
                    profile.bind_address,
                    i64::from(profile.bind_port),
                    profile.target_host,
                    i64::from(profile.target_port),
                    i64::from(profile.auto_start),
                ],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn delete_tunnel_profile(&mut self, id: u64) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM tunnel_profiles WHERE id = ?1",
                params![id as i64],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn delete_tunnel_profiles_for_host(&mut self, host_id: u64) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM tunnel_profiles WHERE host_id = ?1",
                params![host_id as i64],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
