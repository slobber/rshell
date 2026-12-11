use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{params, Connection};

#[derive(Clone, Debug)]
pub struct SessionLogEntry {
    pub id: i64,
    pub session_uid: String,
    pub host_name: String,
    pub host_ip: String,
    pub username: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug)]
pub struct SessionLogRecord {
    pub session_uid: String,
    pub host_name: String,
    pub host_ip: String,
    pub username: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

pub fn ensure_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS session_logs (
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
                ON session_logs(host_ip, created_at);",
        )
        .map_err(|error| error.to_string())
}

pub fn append_lines(
    connection: &mut Connection,
    records: &[SessionLogRecord],
) -> Result<(), String> {
    if records.is_empty() {
        return Ok(());
    }
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    {
        let mut statement = transaction
            .prepare(
                "INSERT INTO session_logs
                    (session_uid, host_name, host_ip, username, content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|error| error.to_string())?;
        for record in records {
            statement
                .execute(params![
                    record.session_uid,
                    record.host_name,
                    record.host_ip,
                    record.username,
                    record.content,
                    record.created_at.timestamp(),
                ])
                .map_err(|error| error.to_string())?;
        }
    }
    transaction.commit().map_err(|error| error.to_string())
}

pub fn search(
    connection: &Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<SessionLogEntry>, String> {
    let limit = limit.clamp(1, 500) as i64;
    let pattern = like_pattern(query.trim());
    let mut statement = connection
        .prepare(
            "SELECT id, session_uid, host_name, host_ip, username, content, created_at
             FROM session_logs
             WHERE content LIKE ?1 ESCAPE '\\'
                OR host_name LIKE ?1 ESCAPE '\\'
                OR host_ip LIKE ?1 ESCAPE '\\'
             ORDER BY id DESC
             LIMIT ?2",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![pattern, limit], |row| {
            Ok(SessionLogEntry {
                id: row.get(0)?,
                session_uid: row.get(1)?,
                host_name: row.get(2)?,
                host_ip: row.get(3)?,
                username: row.get(4)?,
                content: row.get(5)?,
                created_at: Utc
                    .timestamp_opt(row.get::<_, i64>(6)?, 0)
                    .single()
                    .unwrap_or_else(Utc::now),
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn clear(connection: &mut Connection) -> Result<(), String> {
    connection
        .execute("DELETE FROM session_logs", [])
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn delete_before(connection: &mut Connection, cutoff: i64) -> Result<usize, String> {
    connection
        .execute(
            "DELETE FROM session_logs WHERE created_at < ?1",
            params![cutoff],
        )
        .map_err(|error| error.to_string())
}

fn like_pattern(query: &str) -> String {
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for character in query.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_content_and_escapes_wildcards() {
        let mut connection = Connection::open_in_memory().unwrap();
        ensure_schema(&connection).unwrap();
        append_lines(
            &mut connection,
            &[
                SessionLogRecord {
                    session_uid: "session-a".to_owned(),
                    host_name: "prod-01".to_owned(),
                    host_ip: "10.0.0.1".to_owned(),
                    username: "root".to_owned(),
                    content: "nginx: 100% ready".to_owned(),
                    created_at: Utc::now(),
                },
                SessionLogRecord {
                    session_uid: "session-b".to_owned(),
                    host_name: "db-02".to_owned(),
                    host_ip: "10.0.0.2".to_owned(),
                    username: "admin".to_owned(),
                    content: "connection refused".to_owned(),
                    created_at: Utc::now(),
                },
            ],
        )
        .unwrap();

        let hits = search(&connection, "100%", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_uid, "session-a");

        let hits = search(&connection, "db-02", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].content, "connection refused");

        assert!(search(&connection, "missing", 10).unwrap().is_empty());
    }

    #[test]
    fn delete_before_removes_only_older_entries() {
        let mut connection = Connection::open_in_memory().unwrap();
        ensure_schema(&connection).unwrap();
        let old = Utc::now() - chrono::Duration::days(40);
        let recent = Utc::now() - chrono::Duration::days(2);
        append_lines(
            &mut connection,
            &[
                SessionLogRecord {
                    session_uid: "old".to_owned(),
                    host_name: "prod-01".to_owned(),
                    host_ip: "10.0.0.1".to_owned(),
                    username: "root".to_owned(),
                    content: "old line".to_owned(),
                    created_at: old,
                },
                SessionLogRecord {
                    session_uid: "recent".to_owned(),
                    host_name: "prod-01".to_owned(),
                    host_ip: "10.0.0.1".to_owned(),
                    username: "root".to_owned(),
                    content: "recent line".to_owned(),
                    created_at: recent,
                },
            ],
        )
        .unwrap();

        let cutoff = (Utc::now() - chrono::Duration::days(30)).timestamp();
        assert_eq!(delete_before(&mut connection, cutoff).unwrap(), 1);
        let remaining = search(&connection, "", 10).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].session_uid, "recent");
    }

    #[test]
    fn clear_removes_all_session_logs() {
        let mut connection = Connection::open_in_memory().unwrap();
        ensure_schema(&connection).unwrap();
        append_lines(
            &mut connection,
            &[SessionLogRecord {
                session_uid: "session-a".to_owned(),
                host_name: "prod-01".to_owned(),
                host_ip: "10.0.0.1".to_owned(),
                username: "root".to_owned(),
                content: "hello".to_owned(),
                created_at: Utc::now(),
            }],
        )
        .unwrap();

        clear(&mut connection).unwrap();
        assert!(search(&connection, "", 10).unwrap().is_empty());
    }
}
