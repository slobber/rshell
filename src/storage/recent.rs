use chrono::Utc;
use rusqlite::params;

use super::Persistence;

impl Persistence {
    pub fn record_recent_host(&mut self, host_id: u64) -> Result<(), String> {
        let now = Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        self.conn
            .execute(
                "INSERT INTO recent_hosts(host_id, opened_at) VALUES(?1, ?2)
                 ON CONFLICT(host_id) DO UPDATE SET opened_at = excluded.opened_at",
                params![host_id as i64, now],
            )
            .map_err(|error| error.to_string())?;
        self.conn
            .execute(
                "DELETE FROM recent_hosts
                 WHERE host_id NOT IN (
                    SELECT host_id FROM recent_hosts ORDER BY opened_at DESC LIMIT 50
                 )",
                [],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn load_recent_hosts(&self) -> Result<Vec<u64>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT host_id FROM recent_hosts ORDER BY opened_at DESC LIMIT 20")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|error| error.to_string())?;
        rows.map(|row| row.map(|id| id as u64))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn forget_recent_host(&mut self, host_id: u64) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM recent_hosts WHERE host_id = ?1",
                params![host_id as i64],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Persistence;

    #[test]
    fn recent_hosts_track_order_and_removal() {
        let unique = format!(
            "rshell-recent-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let path = std::env::temp_dir().join(unique).join("test.db");
        let mut persistence = Persistence::open(&path).unwrap();
        persistence.record_recent_host(1).unwrap();
        persistence.record_recent_host(2).unwrap();
        persistence.record_recent_host(3).unwrap();
        assert_eq!(persistence.load_recent_hosts().unwrap(), vec![3, 2, 1]);

        persistence.record_recent_host(1).unwrap();
        assert_eq!(persistence.load_recent_hosts().unwrap(), vec![1, 3, 2]);

        persistence.forget_recent_host(3).unwrap();
        assert_eq!(persistence.load_recent_hosts().unwrap(), vec![1, 2]);

        drop(persistence);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
