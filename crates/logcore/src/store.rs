//! SQLite-backed logbook. One file, WAL mode, normalised tables with indexes for the
//! queries a logger actually runs (by call, by entity/band/mode, by upload state).

use crate::model::{Confirmation, Qso, Reference};
use chrono::NaiveDateTime;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::HashMap;
use std::path::Path;

pub type Result<T> = rusqlite::Result<T>;

const SCHEMA_VERSION: i64 = 1;
const TS: &str = "%Y-%m-%d %H:%M:%S";

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS qso (
    id            INTEGER PRIMARY KEY,
    legacy_id     INTEGER UNIQUE,
    call          TEXT NOT NULL COLLATE NOCASE,
    start_utc     TEXT NOT NULL,
    end_utc       TEXT,
    band          TEXT NOT NULL,
    mode          TEXT NOT NULL,
    submode       TEXT NOT NULL DEFAULT '',
    freq_khz      REAL,
    freq_rx_khz   REAL,
    rst_sent      TEXT NOT NULL DEFAULT '',
    rst_rcvd      TEXT NOT NULL DEFAULT '',
    name          TEXT NOT NULL DEFAULT '',
    qth           TEXT NOT NULL DEFAULT '',
    grid          TEXT NOT NULL DEFAULT '',
    country       TEXT NOT NULL DEFAULT '',
    dxcc          INTEGER,
    cqz           INTEGER,
    ituz          INTEGER,
    cont          TEXT NOT NULL DEFAULT '',
    state         TEXT NOT NULL DEFAULT '',
    tx_pwr        REAL,
    comment       TEXT NOT NULL DEFAULT '',
    notes         TEXT NOT NULL DEFAULT '',
    station_call  TEXT NOT NULL DEFAULT '',
    operator      TEXT NOT NULL DEFAULT '',
    my_grid       TEXT NOT NULL DEFAULT '',
    extra         TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS qso_call  ON qso(call);
CREATE INDEX IF NOT EXISTS qso_start ON qso(start_utc);
CREATE INDEX IF NOT EXISTS qso_dxcc  ON qso(dxcc, band, mode);
CREATE UNIQUE INDEX IF NOT EXISTS qso_natural ON qso(call, start_utc, band, mode);

CREATE TABLE IF NOT EXISTS confirmation (
    qso_id    INTEGER NOT NULL REFERENCES qso(id) ON DELETE CASCADE,
    service   TEXT NOT NULL,
    sent      TEXT NOT NULL DEFAULT 'No',
    sent_date TEXT,
    rcvd      TEXT NOT NULL DEFAULT 'No',
    rcvd_date TEXT,
    via       TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (qso_id, service)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS conf_pending ON confirmation(service, sent);
CREATE INDEX IF NOT EXISTS conf_rcvd    ON confirmation(service, rcvd);

CREATE TABLE IF NOT EXISTS reference (
    qso_id    INTEGER NOT NULL REFERENCES qso(id) ON DELETE CASCADE,
    mine      INTEGER NOT NULL,
    award     TEXT NOT NULL,
    reference TEXT NOT NULL,
    grp       TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS ref_qso   ON reference(qso_id);
CREATE INDEX IF NOT EXISTS ref_award ON reference(award, reference);

CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Store> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;
             PRAGMA temp_store=MEMORY; PRAGMA cache_size=-32000;",
        )?;
        conn.execute_batch(&format!("BEGIN; {SCHEMA} COMMIT;"))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        // v2: fingerprint of the server copy, for incremental sync.
        let has_hash: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('qso') WHERE name='remote_hash'")?
            .exists([])?;
        if !has_hash {
            conn.execute_batch("ALTER TABLE qso ADD COLUMN remote_hash INTEGER;")?;
        }
        // v3: backlog of changes not yet written to the server.
        let has_dirty: bool = conn.prepare("SELECT 1 FROM pragma_table_info('qso') WHERE name='dirty'")?.exists([])?;
        if !has_dirty {
            conn.execute_batch("ALTER TABLE qso ADD COLUMN dirty INTEGER NOT NULL DEFAULT 0;")?;
        }
        conn.execute_batch("CREATE TABLE IF NOT EXISTS pending_delete (server_id INTEGER PRIMARY KEY);")?;
        // v4: the server version an unsent edit started from (for 3-way merges).
        let has_base: bool = conn.prepare("SELECT 1 FROM pragma_table_info('qso') WHERE name='base'")?.exists([])?;
        if !has_base {
            conn.execute_batch("ALTER TABLE qso ADD COLUMN base TEXT; ALTER TABLE qso ADD COLUMN base_hash INTEGER;")?;
        }
        conn.execute(
            "INSERT OR IGNORE INTO meta(key,value) VALUES('schema_version', ?1)",
            params![SCHEMA_VERSION.to_string()],
        )?;
        Ok(Store { conn })
    }

    /// Write a consistent copy of the whole log to `dest` (must not exist).
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        self.conn.execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
        Ok(())
    }

    pub fn count(&self) -> Result<i64> {
        self.conn.query_row("SELECT COUNT(*) FROM qso", [], |r| r.get(0))
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Insert a QSO (and its confirmations/references). Sets `qso.id`.
    pub fn insert(&mut self, qso: &mut Qso) -> Result<i64> {
        let tx = self.conn.transaction()?;
        let id = insert_tx(&tx, qso)?;
        tx.commit()?;
        qso.id = Some(id);
        Ok(id)
    }

    /// Insert many QSOs in one transaction. Rows whose (call,start,band,mode) or
    /// legacy id already exist are skipped. Returns (inserted, skipped).
    pub fn insert_many(&mut self, qsos: &mut [Qso]) -> Result<(usize, usize)> {
        let tx = self.conn.transaction()?;
        let (mut ins, mut skip) = (0, 0);
        for q in qsos.iter_mut() {
            match insert_tx(&tx, q) {
                Ok(id) => {
                    q.id = Some(id);
                    ins += 1
                }
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    skip += 1
                }
                Err(e) => return Err(e),
            }
        }
        tx.commit()?;
        Ok((ins, skip))
    }

    pub fn update(&mut self, qso: &Qso) -> Result<()> {
        let id = qso.id.expect("update needs an id");
        let tx = self.conn.transaction()?;
        // keep sync bookkeeping across the rewrite
        let keep: Option<(Option<u32>, i64, Option<String>, Option<u32>)> = tx
            .query_row("SELECT remote_hash, dirty, base, base_hash FROM qso WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?;
        tx.execute("DELETE FROM qso WHERE id=?1", [id])?;
        let mut q = qso.clone();
        insert_tx(&tx, &mut q)?;
        if let Some((h, d, b, bh)) = keep {
            tx.execute("UPDATE qso SET remote_hash=?2, dirty=?3, base=?4, base_hash=?5 WHERE id=?1", params![id, h, d, b, bh])?;
        }
        tx.commit()
    }

    /// Edit a QSO that came from the server: remember the server version it started from
    /// (first edit only), save it, and queue it for writing back.
    pub fn edit_server_qso(&mut self, qso: &Qso) -> Result<()> {
        let id = qso.id.expect("edit needs an id");
        let dirty: i64 = self.conn.query_row("SELECT dirty FROM qso WHERE id=?1", [id], |r| r.get(0)).optional()?.unwrap_or(0);
        if dirty == 0 && qso.legacy_id.is_some() {
            if let Some(before) = self.get(id)? {
                let json = serde_json::to_string(&before).unwrap_or_default();
                self.conn.execute("UPDATE qso SET base=?2, base_hash=remote_hash WHERE id=?1", params![id, json])?;
            }
        }
        self.update(qso)?;
        self.mark_dirty(id)
    }

    /// Server QSOs edited here, each with the server version the edit started from.
    pub fn dirty_with_base(&self) -> Result<Vec<(Qso, Option<Qso>, Option<u32>)>> {
        let mut st = self.conn.prepare("SELECT id, base, base_hash FROM qso WHERE dirty=1 AND legacy_id IS NOT NULL")?;
        let rows: Vec<(i64, Option<String>, Option<u32>)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_>>()?;
        let mut out = Vec::new();
        for (id, base, bh) in rows {
            if let Some(q) = self.get(id)? {
                out.push((q, base.and_then(|b| serde_json::from_str(&b).ok()), bh));
            }
        }
        Ok(out)
    }

    pub fn delete(&mut self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM qso WHERE id=?1", [id])?;
        Ok(())
    }

    /// Server id → (local id, server fingerprint) for every QSO that came from the server.
    pub fn remote_map(&self) -> Result<HashMap<i64, (i64, Option<u32>)>> {
        let mut st = self.conn.prepare("SELECT legacy_id, id, remote_hash FROM qso WHERE legacy_id IS NOT NULL")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, i64>(1)?, r.get::<_, Option<u32>>(2)?))))?;
        rows.collect()
    }

    /// Mark a server QSO as edited here (to be written when writing is allowed).
    pub fn mark_dirty(&mut self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE qso SET dirty=1 WHERE id=?1 AND legacy_id IS NOT NULL", [id])?;
        Ok(())
    }

    /// Server QSOs edited here and not yet written back.
    pub fn dirty(&self) -> Result<Vec<Qso>> {
        self.load_where("dirty=1 AND legacy_id IS NOT NULL", [])
    }

    pub fn clear_dirty(&mut self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE qso SET dirty=0, remote_hash=NULL, base=NULL, base_hash=NULL WHERE id=?1", [id])?;
        Ok(())
    }

    /// Remember that a server QSO was deleted here.
    pub fn queue_server_delete(&mut self, server_id: i64) -> Result<()> {
        self.conn.execute("INSERT OR IGNORE INTO pending_delete(server_id) VALUES(?1)", [server_id])?;
        Ok(())
    }

    pub fn pending_deletes(&self) -> Result<Vec<i64>> {
        let mut st = self.conn.prepare("SELECT server_id FROM pending_delete")?;
        let v = st.query_map([], |r| r.get(0))?.collect();
        v
    }

    pub fn clear_pending_delete(&mut self, server_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM pending_delete WHERE server_id=?1", [server_id])?;
        Ok(())
    }

    /// Changes waiting for the server: (new QSOs, edits, deletes).
    pub fn backlog_counts(&self) -> Result<(i64, i64, i64)> {
        let n = |sql: &str| self.conn.query_row(sql, [], |r| r.get::<_, i64>(0));
        Ok((
            n("SELECT COUNT(*) FROM qso WHERE legacy_id IS NULL")?,
            n("SELECT COUNT(*) FROM qso WHERE dirty=1")?,
            n("SELECT COUNT(*) FROM pending_delete")?,
        ))
    }

    /// Unlink every QSO from the server it came from, for a switch to another server (or
    /// a new, empty database). Nothing is deleted: all QSOs become "logged here", so they are
    /// matched with the new server's copies or sent to it. Returns how many were unlinked.
    pub fn forget_server_links(&mut self) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let n = tx.execute("UPDATE qso SET legacy_id=NULL, remote_hash=NULL, dirty=0, base=NULL, base_hash=NULL WHERE legacy_id IS NOT NULL", [])?;
        tx.execute("DELETE FROM pending_delete", [])?;
        tx.commit()?;
        Ok(n)
    }

    /// QSOs logged here that the server doesn't have yet.
    pub fn local_only(&self) -> Result<Vec<Qso>> {
        self.load_where("legacy_id IS NULL", [])
    }

    /// Link a local QSO to its server copy.
    pub fn set_remote(&mut self, id: i64, server_id: i64, hash: Option<u32>) -> Result<()> {
        self.conn.execute("UPDATE qso SET legacy_id=?2, remote_hash=?3 WHERE id=?1", params![id, server_id, hash])?;
        Ok(())
    }

    /// Apply server changes: insert/replace `upserts` (each with its fingerprint) and remove
    /// QSOs whose server ids are in `deleted`. Returns (added, changed, removed).
    pub fn apply_remote(&mut self, upserts: &mut [(Qso, u32)], deleted: &[i64]) -> Result<(usize, usize, usize)> {
        let tx = self.conn.transaction()?;
        let (mut added, mut changed, mut removed) = (0, 0, 0);
        for (q, hash) in upserts.iter_mut() {
            let sid = q.legacy_id.expect("server QSO has an id");
            let existing: Option<i64> = tx.query_row("SELECT id FROM qso WHERE legacy_id=?1", [sid], |r| r.get(0)).optional()?;
            // A QSO logged here and also on the server under the same call/time/band/mode.
            let twin: Option<i64> = if existing.is_none() {
                tx.query_row(
                    "SELECT id FROM qso WHERE legacy_id IS NULL AND call=?1 AND start_utc=?2 AND band=?3 AND mode=?4",
                    params![q.call, q.start.format(TS).to_string(), q.band, q.mode],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            // Edited here and not yet written back: keep the local version for now.
            if let Some(id) = existing {
                let dirty: i64 = tx.query_row("SELECT dirty FROM qso WHERE id=?1", [id], |r| r.get(0))?;
                if dirty != 0 {
                    continue;
                }
            }
            let keep = existing.or(twin);
            if let Some(id) = keep {
                tx.execute("DELETE FROM qso WHERE id=?1", [id])?;
                q.id = Some(id);
                changed += existing.is_some() as usize;
                added += twin.is_some() as usize;
            } else {
                q.id = None;
                added += 1;
            }
            match insert_tx(&tx, q) {
                Ok(id) => {
                    tx.execute("UPDATE qso SET remote_hash=?2 WHERE id=?1", params![id, *hash])?;
                }
                // Same natural key already linked to another server id: keep the first.
                Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
                    added -= (keep.is_none()) as usize;
                }
                Err(e) => return Err(e),
            }
        }
        for sid in deleted {
            removed += tx.execute("DELETE FROM qso WHERE legacy_id=?1", [sid])?;
            tx.execute("DELETE FROM pending_delete WHERE server_id=?1", [sid])?;
        }
        tx.commit()?;
        Ok((added, changed, removed))
    }

    /// Load every QSO, newest first, with confirmations and references.
    pub fn load_all(&self) -> Result<Vec<Qso>> {
        self.load_where("1=1", [])
    }

    pub fn find_by_call(&self, call: &str) -> Result<Vec<Qso>> {
        self.load_where("call = ?1", [call])
    }

    pub fn get(&self, id: i64) -> Result<Option<Qso>> {
        Ok(self.load_where("id = ?1", [id])?.into_iter().next())
    }

    /// QSOs whose upload to `service` has not happened yet (sent = No/Requested/Queued/Modified).
    pub fn pending_upload(&self, service: &str) -> Result<Vec<Qso>> {
        self.load_where(
            "id IN (SELECT qso_id FROM confirmation WHERE service=?1 AND sent IN ('No','Requested','Queued','Modified'))",
            [service],
        )
    }

    fn load_where<P: rusqlite::Params>(&self, cond: &str, p: P) -> Result<Vec<Qso>> {
        let sql = format!("SELECT {COLS} FROM qso WHERE {cond} ORDER BY start_utc DESC");
        let mut st = self.conn.prepare_cached(&sql)?;
        let mut out: Vec<Qso> = st.query_map(p, row_to_qso)?.collect::<Result<_>>()?;
        if out.is_empty() {
            return Ok(out);
        }
        let index: HashMap<i64, usize> = out.iter().enumerate().map(|(i, q)| (q.id.unwrap(), i)).collect();
        // Child rows: for large result sets one scan of the whole table is faster than IN lists.
        let (csql, rsql) = if out.len() > 500 {
            (
                "SELECT qso_id,service,sent,sent_date,rcvd,rcvd_date,via FROM confirmation".to_string(),
                "SELECT qso_id,mine,award,reference,grp FROM reference".to_string(),
            )
        } else {
            let ids = index.keys().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            (
                format!("SELECT qso_id,service,sent,sent_date,rcvd,rcvd_date,via FROM confirmation WHERE qso_id IN ({ids})"),
                format!("SELECT qso_id,mine,award,reference,grp FROM reference WHERE qso_id IN ({ids})"),
            )
        };
        let mut st = self.conn.prepare(&csql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = index.get(&r.get::<_, i64>(0)?) {
                out[i].confirmations.push(Confirmation {
                    service: r.get(1)?,
                    sent: r.get(2)?,
                    sent_date: r.get(3)?,
                    rcvd: r.get(4)?,
                    rcvd_date: r.get(5)?,
                    via: r.get(6)?,
                });
            }
        }
        let mut st = self.conn.prepare(&rsql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = index.get(&r.get::<_, i64>(0)?) {
                out[i].references.push(Reference {
                    mine: r.get::<_, i64>(1)? != 0,
                    award: r.get(2)?,
                    reference: r.get(3)?,
                    group: r.get(4)?,
                });
            }
        }
        Ok(out)
    }
}

const COLS: &str = "id,legacy_id,call,start_utc,end_utc,band,mode,submode,freq_khz,freq_rx_khz,\
rst_sent,rst_rcvd,name,qth,grid,country,dxcc,cqz,ituz,cont,state,tx_pwr,comment,notes,\
station_call,operator,my_grid,extra";

fn parse_ts(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, TS).unwrap_or_default()
}

fn row_to_qso(r: &Row) -> Result<Qso> {
    let extra: String = r.get(27)?;
    Ok(Qso {
        id: r.get(0)?,
        legacy_id: r.get(1)?,
        call: r.get(2)?,
        start: parse_ts(&r.get::<_, String>(3)?),
        end: r.get::<_, Option<String>>(4)?.map(|s| parse_ts(&s)),
        band: r.get(5)?,
        mode: r.get(6)?,
        submode: r.get(7)?,
        freq_khz: r.get(8)?,
        freq_rx_khz: r.get(9)?,
        rst_sent: r.get(10)?,
        rst_rcvd: r.get(11)?,
        name: r.get(12)?,
        qth: r.get(13)?,
        grid: r.get(14)?,
        country: r.get(15)?,
        dxcc: r.get(16)?,
        cqz: r.get(17)?,
        ituz: r.get(18)?,
        cont: r.get(19)?,
        state: r.get(20)?,
        tx_pwr: r.get(21)?,
        comment: r.get(22)?,
        notes: r.get(23)?,
        station_call: r.get(24)?,
        operator: r.get(25)?,
        my_grid: r.get(26)?,
        extra: serde_json::from_str(&extra).unwrap_or_default(),
        confirmations: vec![],
        references: vec![],
    })
}

fn insert_tx(tx: &rusqlite::Transaction, q: &mut Qso) -> Result<i64> {
    let extra = serde_json::to_string(&q.extra).unwrap_or_else(|_| "{}".into());
    tx.execute(
        &format!("INSERT INTO qso({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28)"),
        params![
            q.id,
            q.legacy_id,
            q.call.trim().to_ascii_uppercase(),
            q.start.format(TS).to_string(),
            q.end.map(|e| e.format(TS).to_string()),
            q.band,
            q.mode,
            q.submode,
            q.freq_khz,
            q.freq_rx_khz,
            q.rst_sent,
            q.rst_rcvd,
            q.name,
            q.qth,
            q.grid,
            q.country,
            q.dxcc,
            q.cqz,
            q.ituz,
            q.cont,
            q.state,
            q.tx_pwr,
            q.comment,
            q.notes,
            q.station_call,
            q.operator,
            q.my_grid,
            extra
        ],
    )?;
    let id = tx.last_insert_rowid();
    {
        let mut st = tx.prepare_cached(
            "INSERT OR REPLACE INTO confirmation(qso_id,service,sent,sent_date,rcvd,rcvd_date,via) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        )?;
        for c in &q.confirmations {
            st.execute(params![id, c.service, c.sent, c.sent_date, c.rcvd, c.rcvd_date, c.via])?;
        }
        let mut st = tx.prepare_cached(
            "INSERT INTO reference(qso_id,mine,award,reference,grp) VALUES(?1,?2,?3,?4,?5)",
        )?;
        for r in &q.references {
            st.execute(params![id, r.mine as i64, r.award, r.reference, r.group])?;
        }
    }
    q.id = Some(id);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn sample(call: &str, min: u32) -> Qso {
        let mut q = Qso {
            call: call.into(),
            start: NaiveDate::from_ymd_opt(2026, 11, 27).unwrap().and_hms_opt(14, min, 0).unwrap(),
            band: "20m".into(),
            mode: "CW".into(),
            freq_khz: Some(14027.0),
            ..Default::default()
        };
        q.confirmation_mut("LOTW").sent = "No".into();
        q.confirmation_mut("QRZCOM").sent = "Yes".into();
        q.references.push(Reference { mine: false, award: "DXCC".into(), reference: "35".into(), group: "OC".into() });
        q
    }

    #[test]
    fn roundtrip_and_queries() {
        let mut s = Store::open_in_memory().unwrap();
        let mut q = sample("vk9xy", 13);
        s.insert(&mut q).unwrap();
        let (ins, skip) = s.insert_many(&mut [sample("VK9XY", 13), sample("JA1ABC", 20)]).unwrap();
        assert_eq!((ins, skip), (1, 1));
        assert_eq!(s.count().unwrap(), 2);
        let got = s.find_by_call("vk9xy").unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].call, "VK9XY");
        assert_eq!(got[0].confirmations.len(), 2);
        assert_eq!(got[0].references[0].reference, "35");
        assert_eq!(s.pending_upload("LOTW").unwrap().len(), 2);
        assert_eq!(s.pending_upload("QRZCOM").unwrap().len(), 0);
        let mut e = got[0].clone();
        e.name = "Gregg".into();
        s.update(&e).unwrap();
        assert_eq!(s.get(e.id.unwrap()).unwrap().unwrap().name, "Gregg");
        s.delete(e.id.unwrap()).unwrap();
        assert_eq!(s.count().unwrap(), 1);
        assert_eq!(s.load_all().unwrap()[0].call, "JA1ABC");
    }

    #[test]
    fn remote_sync() {
        let mut s = Store::open_in_memory().unwrap();
        // logged locally first
        let mut local = sample("K1ABC", 30);
        s.insert(&mut local).unwrap();
        assert_eq!(s.local_only().unwrap().len(), 1);
        // server sends the same QSO (other client) plus a new one
        let mut a = sample("K1ABC", 30);
        a.legacy_id = Some(111);
        let mut b = sample("DL1XYZ", 31);
        b.legacy_id = Some(222);
        let (add, chg, del) = s.apply_remote(&mut [(a, 7), (b, 8)], &[]).unwrap();
        assert_eq!((add, chg, del), (2, 0, 0));
        assert_eq!(s.count().unwrap(), 2);
        assert!(s.local_only().unwrap().is_empty());
        assert_eq!(s.remote_map().unwrap().get(&111).unwrap().1, Some(7));
        // server changes one, deletes the other
        let mut b2 = sample("DL1XYZ", 31);
        b2.legacy_id = Some(222);
        b2.name = "Hans".into();
        let (add, chg, del) = s.apply_remote(&mut [(b2, 9)], &[111]).unwrap();
        assert_eq!((add, chg, del), (0, 1, 1));
        let all = s.load_all().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].name, "Hans");
        // edited here while offline: a server change must not overwrite it
        let id = all[0].id.unwrap();
        s.mark_dirty(id).unwrap();
        let mut b3 = sample("DL1XYZ", 31);
        b3.legacy_id = Some(222);
        b3.name = "Server name".into();
        s.apply_remote(&mut [(b3, 10)], &[]).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().name, "Hans");
        assert_eq!(s.dirty().unwrap().len(), 1);
        s.queue_server_delete(999).unwrap();
        assert_eq!(s.backlog_counts().unwrap(), (0, 1, 1));
    }
}
