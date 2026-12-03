use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use ops_core::model::{ProbeHeartbeat, TimeseriesPoint};
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("failed to create data dir {}", data_dir.display()))?;
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));

        let db_path = data_dir.join("ops-console.db");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("failed to open sqlite {}", db_path.display()))?;
        let _ = std::fs::set_permissions(&db_path, std::fs::Permissions::from_mode(0o600));

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS timeseries (
                 ts TEXT NOT NULL,
                 cpu_user_pct REAL NOT NULL,
                 cpu_steal_pct REAL NOT NULL,
                 mem_used_pct REAL NOT NULL,
                 root_disk_pct INTEGER NOT NULL,
                 data_disk_pct INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_timeseries_ts ON timeseries(ts);
             CREATE TABLE IF NOT EXISTS probe_heartbeats (
                 node_id TEXT PRIMARY KEY,
                 payload TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             );",
        )?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn insert_timeseries(&self, point: &TimeseriesPoint) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO timeseries (ts, cpu_user_pct, cpu_steal_pct, mem_used_pct, root_disk_pct, data_disk_pct)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                point.timestamp.to_rfc3339(),
                point.cpu_user_pct,
                point.cpu_steal_pct,
                point.mem_used_pct,
                point.root_disk_pct as i64,
                point.data_disk_pct.map(|v| v as i64),
            ],
        )?;
        // Keep last 7 days (~20k points at 30s interval)
        conn.execute(
            "DELETE FROM timeseries WHERE ts < datetime('now', '-7 days')",
            [],
        )?;
        Ok(())
    }

    pub fn recent_timeseries(&self, limit: usize) -> Result<Vec<TimeseriesPoint>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT ts, cpu_user_pct, cpu_steal_pct, mem_used_pct, root_disk_pct, data_disk_pct
             FROM timeseries ORDER BY ts DESC LIMIT ?1",
        )?;
        let mut rows = stmt
            .query_map(params![limit as i64], |r| {
                let ts_raw: String = r.get(0)?;
                let ts = DateTime::parse_from_rfc3339(&ts_raw)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                let data_disk: Option<i64> = r.get(5)?;
                Ok(TimeseriesPoint {
                    timestamp: ts,
                    cpu_user_pct: r.get(1)?,
                    cpu_steal_pct: r.get(2)?,
                    mem_used_pct: r.get(3)?,
                    root_disk_pct: r.get::<_, i64>(4)? as u8,
                    data_disk_pct: data_disk.map(|v| v as u8),
                })
            })?
            .filter_map(|r| r.ok())
            .collect::<Vec<_>>();
        rows.reverse();
        Ok(rows)
    }

    pub fn upsert_heartbeat(&self, hb: &ProbeHeartbeat) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let payload = serde_json::to_string(hb)?;
        conn.execute(
            "INSERT INTO probe_heartbeats (node_id, payload, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(node_id) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at",
            params![hb.node_id, payload, hb.timestamp.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn load_heartbeats(&self) -> Result<HashMap<String, ProbeHeartbeat>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT node_id, payload FROM probe_heartbeats")?;
        let mut map = HashMap::new();
        let rows = stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let payload: String = r.get(1)?;
            Ok((id, payload))
        })?;
        for row in rows.flatten() {
            if let Ok(hb) = serde_json::from_str::<ProbeHeartbeat>(&row.1) {
                map.insert(row.0, hb);
            }
        }
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_timeseries_and_heartbeats() {
        let dir = std::env::temp_dir().join(format!("ops-console-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir).unwrap();

        store
            .insert_timeseries(&TimeseriesPoint {
                timestamp: Utc::now(),
                cpu_user_pct: 12.5,
                cpu_steal_pct: 0.4,
                mem_used_pct: 25.0,
                root_disk_pct: 56,
                data_disk_pct: Some(53),
            })
            .unwrap();
        let pts = store.recent_timeseries(10).unwrap();
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0].root_disk_pct, 56);
        assert_eq!(pts[0].data_disk_pct, Some(53));

        let hb = ProbeHeartbeat {
            node_id: "edge-1".into(),
            hostname: "edge-1".into(),
            cpu_cores: 1,
            mem_used_mib: 180,
            mem_total_mib: 458,
            mem_avail_mib: 278,
            disk_used_pct: 53,
            disk_avail_gib: 4.2,
            load_1m: 0.05,
            uptime_secs: 86400,
            services: vec!["sing-box".into()],
            timestamp: Utc::now(),
        };
        store.upsert_heartbeat(&hb).unwrap();
        let loaded = store.load_heartbeats().unwrap();
        assert_eq!(loaded["edge-1"].mem_avail_mib, 278);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
