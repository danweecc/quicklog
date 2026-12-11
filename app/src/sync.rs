//! Background sync with the shared MySQL/MariaDB log.
//!
//! The app always opens from the local cache. This thread then compares row fingerprints
//! with the server, downloads only new or changed QSOs, drops deleted ones, and (only when
//! writes are allowed) uploads QSOs logged here, skipping ones another client already logged.

use crate::app::journal;
use crate::settings::{data_dir, Database};
use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use l4o_import::WriteOutcome;
use logcore::worked::WorkedIndex;
use logcore::{Qso, Store};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum Cmd {
    /// Sync now (e.g. right after logging a QSO).
    Now,
    Configure(Database),
    Shutdown,
}

pub enum Event {
    Status(String),
    /// The local cache changed: fresh log + index to show.
    Changed { log: Vec<Qso>, worked: WorkedIndex, summary: String },
    Error(String),
}

pub struct SyncHandle {
    tx: Sender<Cmd>,
    pub events: Receiver<Event>,
}

impl SyncHandle {
    pub fn start(db: Database, notify: Arc<dyn Fn() + Send + Sync>) -> SyncHandle {
        let (tx, rx) = unbounded();
        let (etx, erx) = unbounded();
        std::thread::Builder::new()
            .name("sync".into())
            .spawn(move || worker(db, rx, etx, notify))
            .expect("spawn sync");
        SyncHandle { tx, events: erx }
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

impl Drop for SyncHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

fn worker(mut db: Database, rx: Receiver<Cmd>, tx: Sender<Event>, notify: Arc<dyn Fn() + Send + Sync>) {
    let send = |e: Event| {
        let _ = tx.send(e);
        notify();
    };
    // Give the UI a moment to finish opening before the first sync.
    let mut next = Instant::now() + Duration::from_millis(300);
    let mut pending: Vec<Cmd> = Vec::new();
    loop {
        let wait = next.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Cmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Configure(d)) => {
                db = d;
                next = Instant::now();
                continue;
            }
            Ok(Cmd::Now) => next = Instant::now(),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() < next {
            continue;
        }
        next = Instant::now() + Duration::from_secs(db.sync_every_secs.max(10) as u64);
        if !db.server_enabled || db.host.is_empty() {
            pending.clear();
            continue;
        }
        match sync_once(&db, &mut pending, &send) {
            Ok(Some((log, worked, summary))) => send(Event::Changed { log, worked, summary }),
            Ok(None) => {}
            Err(e) => {
                journal(&format!("sync error: {e:#}"));
                send(Event::Error(format!("Server log: {e}")));
                next = Instant::now() + Duration::from_secs(30);
            }
        }
    }
}

type Loaded = (Vec<Qso>, WorkedIndex, String);

fn sync_once(db: &Database, pending: &mut Vec<Cmd>, send: &dyn Fn(Event)) -> anyhow::Result<Option<Loaded>> {
    let t = Instant::now();
    let src = db.source();
    let mut store = Store::open(data_dir().join("log.sqlite"))?;
    let mut changed_local = false;
    let mut notes = Vec::new();

    // 0. Which server is this? The cache remembers the one its QSOs came from. On another
    //    server (or a new, empty database) those links mean nothing, and following them would
    //    remove every QSO here that the server "no longer has". Instead, unlink them all: they
    //    are then matched with the server's copies, or sent to it.
    let mut rehomed = false;
    {
        let mut ro = src.connect(false)?;
        let ident = l4o_import::server_identity(&mut ro)?;
        let bound = store.meta("server")?;
        let server_empty = l4o_import::log_is_empty(&mut ro)?;
        let other_server = bound.as_deref().is_some_and(|b| b != ident);
        if other_server || server_empty {
            let n = store.forget_server_links()?;
            if n > 0 {
                journal(&format!("server is now {ident} (was {}): {n} QSOs unlinked from the old server", bound.as_deref().unwrap_or("unknown")));
                notes.push(format!("new server: {n} QSOs to match or send"));
                changed_local = true;
                rehomed = !server_empty;
            }
        }
        if bound.as_deref() != Some(ident.as_str()) {
            store.set_meta("server", &ident)?;
        }
    }

    // 1. Uploads (only when allowed). Everything queued while writing was off is
    //    reconciled here too: deletes, edits, then new QSOs (each checked for duplicates).
    //    Just after a switch to a server that already has QSOs, download first so the copies
    //    it has are matched by call and time, and only the rest is sent (next round).
    pending.clear();
    if db.allow_writes && !rehomed {
        let mut rw = src.connect(true)?;
        let mut deleted = 0;
        for sid in store.pending_deletes()? {
            l4o_import::delete(&mut rw, sid)?;
            store.clear_pending_delete(sid)?;
            journal(&format!("server delete {sid}"));
            deleted += 1;
        }
        let mut edited = 0;
        let mut merged = 0;
        for (q, base, base_hash) in store.dirty_with_base()? {
            match l4o_import::update_merged(&mut rw, &q, base.as_ref(), base_hash)? {
                l4o_import::EditOutcome::Written => edited += 1,
                l4o_import::EditOutcome::Merged => {
                    merged += 1;
                    journal(&format!("merged edit of {} {} with another client's change", q.call, q.legacy_id.unwrap_or(0)));
                }
                l4o_import::EditOutcome::Gone => journal(&format!("{} {} was deleted on the server; edit dropped", q.call, q.legacy_id.unwrap_or(0))),
            }
            store.clear_dirty(q.id.unwrap())?;
            journal(&format!("server update {} {}", q.call, q.legacy_id.unwrap_or(0)));
        }
        if merged > 0 {
            notes.push(format!("{merged} edits merged with other clients' changes"));
        }
        let mut sent = 0;
        let mut dups = 0;
        // Server QSOs already linked to one here: a second QSO here (say FT8 then FT4 with the
        // same station a minute apart) is its own contact, not a copy of that one.
        let mut linked: std::collections::HashSet<i64> = store.remote_map()?.into_keys().collect();
        let to_send = store.local_only()?;
        let cols = if to_send.is_empty() { Vec::new() } else { l4o_import::log_columns(&mut rw)? };
        for (i, q) in to_send.iter().enumerate() {
            if to_send.len() > 200 && i % 200 == 0 {
                send(Event::Status(format!("Server log: sending {} of {} QSOs…", i, to_send.len())));
            }
            let q = q.clone();
            let mut outcome = l4o_import::insert_with(&mut rw, &cols, &q, db.duplicate_window_secs as i64)?;
            if let WriteOutcome::Duplicate(id) = outcome {
                if linked.contains(&id) {
                    outcome = l4o_import::insert_with(&mut rw, &cols, &q, 0)?;
                }
            }
            if let WriteOutcome::Duplicate(id) = outcome {
                if linked.contains(&id) {
                    journal(&format!("{} {} looks like a copy of server QSO {id}, which is already linked; kept here only", q.call, q.start));
                    continue;
                }
            }
            match outcome {
                WriteOutcome::Inserted(id) => {
                    linked.insert(id);
                    store.set_remote(q.id.unwrap(), id, None)?;
                    journal(&format!("server insert {} {} -> {id}", q.call, q.start));
                    sent += 1;
                }
                WriteOutcome::Duplicate(id) => {
                    // Another client already logged it: link to theirs, don't write.
                    linked.insert(id);
                    store.set_remote(q.id.unwrap(), id, None)?;
                    journal(&format!("server duplicate {} {} = {id}", q.call, q.start));
                    dups += 1;
                }
            }
        }
        changed_local |= deleted + edited + sent + dups > 0;
        for (n, what) in [(sent, "sent"), (dups, "already on server"), (edited, "edits sent"), (deleted, "deletes sent")] {
            if n > 0 {
                notes.push(format!("{n} {what}"));
            }
        }
    }

    // 2. Downloads (read-only session).
    let mut ro = src.connect(false)?;
    let remote = l4o_import::fingerprints(&mut ro)?;
    let local = store.remote_map()?;
    let remote_ids: HashMap<i64, u32> = remote.iter().copied().collect();
    // QSOs deleted here but not yet on the server must not come back.
    let deleting: std::collections::HashSet<i64> = store.pending_deletes()?.into_iter().collect();
    let need: Vec<i64> = remote
        .iter()
        .filter(|(id, _)| !deleting.contains(id))
        .filter(|(id, h)| local.get(id).map(|(_, lh)| *lh != Some(*h)).unwrap_or(true))
        .map(|(id, _)| *id)
        .collect();
    let gone: Vec<i64> = local.keys().filter(|id| !remote_ids.contains_key(id)).copied().collect();
    if !need.is_empty() {
        send(Event::Status(format!("Server log: fetching {} QSOs…", need.len())));
        let fetched = l4o_import::read_by_ids(&mut ro, &need)?;
        let mut ups: Vec<(Qso, u32)> = fetched
            .into_iter()
            .filter_map(|q| {
                let h = *remote_ids.get(&q.legacy_id?)?;
                Some((q, h))
            })
            .collect();
        let (a, c, _) = store.apply_remote(&mut ups, &[])?;
        if a > 0 {
            notes.push(format!("{a} new"));
        }
        if c > 0 {
            notes.push(format!("{c} changed"));
        }
        changed_local |= a + c > 0;
    }
    if !gone.is_empty() {
        let (_, _, r) = store.apply_remote(&mut [], &gone)?;
        if r > 0 {
            notes.push(format!("{r} removed"));
            changed_local = true;
        }
    }
    let summary = if notes.is_empty() {
        format!("Server log in sync ({} QSOs, {} ms)", remote.len(), t.elapsed().as_millis())
    } else {
        format!("Server log: {} ({} ms)", notes.join(", "), t.elapsed().as_millis())
    };
    if !notes.is_empty() {
        journal(&summary);
    }
    let (new_here, edits, dels) = store.backlog_counts()?;
    let waiting = new_here + edits + dels;
    let summary = if waiting > 0 && !db.allow_writes {
        format!("{summary} | {waiting} change(s) waiting to be written")
    } else {
        summary
    };
    if rehomed && db.allow_writes {
        // Send what the new server didn't already have.
        return match sync_once(db, pending, send)? {
            Some((log, worked, s2)) => Ok(Some((log, worked, format!("{summary}; {s2}")))),
            None => {
                let log = store.load_all()?;
                let worked = WorkedIndex::build(&log);
                Ok(Some((log, worked, summary)))
            }
        };
    }
    if !changed_local {
        send(Event::Status(summary));
        return Ok(None);
    }
    let log = store.load_all()?;
    let worked = WorkedIndex::build(&log);
    Ok(Some((log, worked, summary)))
}

/// Check that a server is reachable and has a Log4OM log table (read-only).
pub fn test_connection(db: &Database) -> String {
    let t = Instant::now();
    match db.source().connect(false).and_then(|mut c| l4o_import::fingerprints(&mut c)) {
        Ok(rows) => format!("Connected: {} QSOs on the server ({} ms)", rows.len(), t.elapsed().as_millis()),
        Err(e) => {
            let msg = format!("{e:#}");
            if msg.contains("Unknown database") || msg.contains("no Log4OM 'log' table") || msg.contains("doesn't exist") {
                format!("Failed: {msg}. Use \"Create empty database\" to set it up.")
            } else {
                format!("Failed: {msg}")
            }
        }
    }
}

/// Create the database with Log4OM's tables if the server doesn't have it yet.
pub fn create_database(db: &Database) -> String {
    match db.source().create_database() {
        Ok(l4o_import::CreateOutcome::Created) => format!("Created an empty Log4OM database \"{}\" on {}", db.name.trim(), db.host),
        Ok(l4o_import::CreateOutcome::AlreadyThere(n)) => format!("\"{}\" already has a Log4OM log ({n} QSOs); nothing was changed", db.name.trim()),
        Err(e) => format!("Failed: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    //! Runs only against the LOCAL test server (127.0.0.1:33306/log4om_test).
    //! QL_TEST_DB=1 cargo test -p quicklog sync -- --nocapture
    use super::*;
    use chrono::NaiveDate;
    use mysql::prelude::Queryable;

    #[test]
    fn sync_with_test_server() {
        if std::env::var("QL_TEST_DB").is_err() {
            return;
        }
        let dir = std::env::temp_dir().join("quicklog-synctest");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("QUICKLOG_DATA", &dir);
        let db = Database {
            server_enabled: true,
            host: "127.0.0.1".into(),
            port: 33306,
            user: "quicklog".into(),
            password: "quicklog".into(),
            name: "log4om_test".into(),
            allow_writes: true,
            duplicate_window_secs: 180,
            sync_every_secs: 60,
        };
        let mut rw = db.source().connect(true).unwrap();
        rw.query_drop("DELETE FROM log WHERE callsign IN ('ZZ9AA','ZZ9BB','ZZ9CC')").unwrap();
        let noop = |_e: Event| {};

        // 1. Empty cache: first sync downloads everything.
        let t = Instant::now();
        let r = sync_once(&db, &mut vec![], &noop).unwrap().unwrap();
        let n = r.0.len();
        println!("first sync: {n} QSOs in {:?} ({})", t.elapsed(), r.2);
        assert!(n > 1000);
        // 2. Nothing changed: quick no-op.
        let t = Instant::now();
        assert!(sync_once(&db, &mut vec![], &noop).unwrap().is_none());
        println!("no-op sync in {:?}", t.elapsed());

        // 3. Log a QSO here → uploaded.
        let when = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap().and_hms_opt(16, 0, 0).unwrap();
        let mk = |call: &str, secs: i64| Qso { call: call.into(), start: when + chrono::Duration::seconds(secs), band: "20m".into(), mode: "FT8".into(), station_call: "9V1ZV".into(), ..Default::default() };
        let mut store = Store::open(data_dir().join("log.sqlite")).unwrap();
        store.insert(&mut mk("ZZ9AA", 0)).unwrap();
        let r = sync_once(&db, &mut vec![], &noop).unwrap().unwrap();
        println!("{}", r.2);
        let c: i64 = rw.query_first("SELECT COUNT(*) FROM log WHERE callsign='ZZ9AA'").unwrap().unwrap();
        assert_eq!(c, 1);

        // 4. Another client logged ZZ9BB 40 s earlier; we log it too → no second copy.
        l4o_import::insert(&mut rw, &mk("ZZ9BB", -40), 0).unwrap();
        store.insert(&mut mk("ZZ9BB", 0)).unwrap();
        let r = sync_once(&db, &mut vec![], &noop).unwrap().unwrap();
        println!("{}", r.2);
        let c: i64 = rw.query_first("SELECT COUNT(*) FROM log WHERE callsign='ZZ9BB'").unwrap().unwrap();
        assert_eq!(c, 1, "duplicate written");
        assert!(store.local_only().unwrap().is_empty());

        // 5. Backlog while writing is OFF: new QSO, edit, delete stay local...
        let mut off = db.clone();
        off.allow_writes = false;
        store.insert(&mut mk("ZZ9CC", 600)).unwrap();
        let aa = store.find_by_call("ZZ9AA").unwrap().remove(0);
        let mut aa2 = aa.clone();
        aa2.name = "Edited offline".into();
        store.update(&aa2).unwrap();
        store.mark_dirty(aa.id.unwrap()).unwrap();
        let bb = store.find_by_call("ZZ9BB").unwrap().remove(0);
        store.queue_server_delete(bb.legacy_id.unwrap()).unwrap();
        store.delete(bb.id.unwrap()).unwrap();
        let r = sync_once(&off, &mut vec![], &noop).unwrap();
        println!("writes off: {:?}", r.map(|x| x.2));
        let c: i64 = rw.query_first("SELECT COUNT(*) FROM log WHERE callsign IN ('ZZ9BB','ZZ9CC') OR name='Edited offline'").unwrap().unwrap();
        assert_eq!(c, 1, "only ZZ9BB should still be on the server");
        // ...and are all reconciled when writing is switched on.
        let r = sync_once(&db, &mut vec![], &noop).unwrap().unwrap();
        println!("writes on: {}", r.2);
        let n_cc: i64 = rw.query_first("SELECT COUNT(*) FROM log WHERE callsign='ZZ9CC'").unwrap().unwrap();
        let n_bb: i64 = rw.query_first("SELECT COUNT(*) FROM log WHERE callsign='ZZ9BB'").unwrap().unwrap();
        let n_ed: i64 = rw.query_first("SELECT COUNT(*) FROM log WHERE name='Edited offline'").unwrap().unwrap();
        assert_eq!((n_cc, n_bb, n_ed), (1, 0, 1));
        assert_eq!(store.backlog_counts().unwrap(), (0, 0, 0));
        rw.query_drop("DELETE FROM log WHERE callsign='ZZ9CC'").unwrap();

        // 6. Deleted on the server → removed here.
        rw.query_drop("DELETE FROM log WHERE callsign IN ('ZZ9AA','ZZ9BB')").unwrap();
        let r = sync_once(&db, &mut vec![], &noop).unwrap().unwrap();
        println!("{}", r.2);
        assert_eq!(r.0.len(), n);
    }
    /// Point a full cache at a brand-new database: nothing here is lost, everything is sent
    /// once writes are on, and going back to the first server writes no second copies.
    /// LOCAL test server only; uses the throwaway `test_blank2` database.
    #[test]
    fn switch_to_new_empty_database() {
        if std::env::var("QL_TEST_DB").is_err() {
            return;
        }
        let dir = std::env::temp_dir().join("quicklog-switchtest");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("QUICKLOG_DATA", &dir);
        let old = Database {
            server_enabled: true,
            host: "127.0.0.1".into(),
            port: 33306,
            user: "quicklog".into(),
            password: "quicklog".into(),
            name: "log4om_test".into(),
            allow_writes: false,
            duplicate_window_secs: 180,
            sync_every_secs: 60,
        };
        let noop = |_e: Event| {};
        let n = sync_once(&old, &mut vec![], &noop).unwrap().unwrap().0.len();
        let old_count = || -> i64 { old.source().connect(false).unwrap().query_first("SELECT COUNT(*) FROM log").unwrap().unwrap() };
        let before = old_count();

        let mut new = old.clone();
        new.name = "test_blank2".into();
        let mut c = old.source().connect(true).unwrap();
        c.query_drop("DROP DATABASE IF EXISTS test_blank2").unwrap();
        assert_eq!(new.source().create_database().unwrap(), l4o_import::CreateOutcome::Created);

        // Read-only on the empty database: every QSO stays here.
        let r = sync_once(&new, &mut vec![], &noop).unwrap();
        let store = Store::open(data_dir().join("log.sqlite")).unwrap();
        assert_eq!(store.count().unwrap() as usize, n, "QSOs were removed: {:?}", r.map(|x| x.2));
        assert_eq!(store.backlog_counts().unwrap().0 as usize, n);

        // Writes on: the whole log is sent.
        new.allow_writes = true;
        let t = Instant::now();
        let r = sync_once(&new, &mut vec![], &noop).unwrap().unwrap();
        println!("sent to the new database in {:?}: {}", t.elapsed(), r.2);
        let sent: i64 = new.source().connect(false).unwrap().query_first("SELECT COUNT(*) FROM log").unwrap().unwrap();
        assert_eq!(r.0.len(), n);
        let (left, e, d) = store.backlog_counts().unwrap();
        assert_eq!((e, d), (0, 0));
        assert!((left as usize) < n / 1000, "{left} QSOs not sent");
        println!("{n} QSOs here, {sent} on the new server");
        assert!(sent as usize > n * 99 / 100);
        assert!(sync_once(&new, &mut vec![], &noop).unwrap().is_none(), "second sync should be a no-op");

        // Back to the first server with writes on: matched, not written again.
        let mut back = old.clone();
        back.allow_writes = true;
        let t = Instant::now();
        let r = sync_once(&back, &mut vec![], &noop).unwrap().unwrap();
        println!("back on the first server in {:?}: {}", t.elapsed(), r.2);
        assert_eq!(old_count(), before, "copies written to the first server");
        assert_eq!(store.count().unwrap() as usize, n);
        c.query_drop("DROP DATABASE test_blank2").unwrap();
    }
}
