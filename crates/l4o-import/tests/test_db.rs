//! Runs only against the LOCAL test database (127.0.0.1:33306/log4om_test), never the live server.
//! QL_TEST_DB=1 cargo test -p l4o-import --test test_db -- --nocapture
use chrono::NaiveDate;
use l4o_import::*;
use logcore::Qso;

fn src() -> Source {
    Source { host: "127.0.0.1".into(), port: 33306, user: "quicklog".into(), password: "quicklog".into(), database: "log4om_test".into() }
}

#[test]
fn sync_and_write_against_test_db() {
    if std::env::var("QL_TEST_DB").is_err() {
        eprintln!("skipped (set QL_TEST_DB=1 with the local test server running)");
        return;
    }
    let s = src();
    assert_eq!(s.host, "127.0.0.1", "tests must only touch the local test server");
    let mut ro = s.connect(false).unwrap();
    let t = std::time::Instant::now();
    let fp = fingerprints(&mut ro).unwrap();
    println!("fingerprints: {} rows in {:?}", fp.len(), t.elapsed());
    assert!(fp.len() > 1000);
    let some: Vec<i64> = fp.iter().take(3).map(|x| x.0).collect();
    assert_eq!(read_by_ids(&mut ro, &some).unwrap().len(), 3);

    // Read-only session must refuse writes.
    let q0 = Qso { call: "ZZ9TEST".into(), start: NaiveDate::from_ymd_opt(2026, 11, 29).unwrap().and_hms_opt(15, 0, 0).unwrap(), band: "20m".into(), mode: "FT8".into(), station_call: "9V1ZV".into(), freq_khz: Some(14074.0), ..Default::default() };
    assert!(insert(&mut ro, &q0, 180).is_err(), "read-only session wrote!");

    let mut rw = s.connect(true).unwrap();
    // clean up from earlier runs
    rw.query_drop_compat("DELETE FROM log WHERE callsign = 'ZZ9TEST'");
    let id = match insert(&mut rw, &q0, 180).unwrap() { WriteOutcome::Inserted(i) => i, o => panic!("{o:?}") };
    // Another client logs the same FT8 QSO 40 s later (or as FT4): duplicate, nothing written.
    let mut q1 = q0.clone();
    q1.start = q1.start + chrono::Duration::seconds(40);
    assert_eq!(insert(&mut rw, &q1, 180).unwrap(), WriteOutcome::Duplicate(id));
    q1.mode = "FT4".into();
    assert_eq!(insert(&mut rw, &q1, 180).unwrap(), WriteOutcome::Duplicate(id));
    // Outside the window, or another band: a new QSO.
    let mut q2 = q0.clone();
    q2.band = "40m".into();
    let id2 = match insert(&mut rw, &q2, 180).unwrap() { WriteOutcome::Inserted(i) => i, o => panic!("{o:?}") };
    // Update and read back
    let mut back = read_by_ids(&mut rw, &[id]).unwrap().remove(0);
    assert_eq!(back.call, "ZZ9TEST");
    assert_eq!(back.confirmation("LOTW").unwrap().sent, "No");
    back.name = "Test Name".into();
    update(&mut rw, &back).unwrap();
    assert_eq!(read_by_ids(&mut rw, &[id]).unwrap()[0].name, "Test Name");
    delete(&mut rw, id).unwrap();
    delete(&mut rw, id2).unwrap();
    assert!(read_by_ids(&mut rw, &[id, id2]).unwrap().is_empty());
}

trait Compat { fn query_drop_compat(&mut self, q: &str); }
impl Compat for mysql::Conn {
    fn query_drop_compat(&mut self, q: &str) { use mysql::prelude::Queryable; self.query_drop(q).unwrap(); }
}

#[test]
fn concurrent_edit_is_merged() {
    if std::env::var("QL_TEST_DB").is_err() {
        return;
    }
    use mysql::prelude::Queryable;
    let s = src();
    let mut rw = s.connect(true).unwrap();
    rw.query_drop("DELETE FROM log WHERE callsign = 'ZZ9MRG'").unwrap();
    let q0 = Qso { call: "ZZ9MRG".into(), start: NaiveDate::from_ymd_opt(2026, 11, 29).unwrap().and_hms_opt(17, 0, 0).unwrap(), band: "20m".into(), mode: "CW".into(), station_call: "9V1ZV".into(), name: "Old".into(), ..Default::default() };
    let id = match insert(&mut rw, &q0, 180).unwrap() { WriteOutcome::Inserted(i) => i, o => panic!("{o:?}") };
    // our client starts an edit from this version
    let base = read_by_ids(&mut rw, &[id]).unwrap().remove(0);
    let base_hash = fingerprints(&mut rw).unwrap().into_iter().find(|(i, _)| *i == id).unwrap().1;
    // meanwhile another client marks it LoTW-confirmed and adds a comment
    rw.exec_drop("UPDATE log SET comment = 'from other client', qsoconfirmations = JSON_REPLACE(qsoconfirmations, '$[2].R', 'Yes') WHERE qsoid = ?", (id,)).unwrap();
    // our edit: fix the name only
    let mut local = base.clone();
    local.name = "New Name".into();
    assert_eq!(update_merged(&mut rw, &local, Some(&base), Some(base_hash)).unwrap(), EditOutcome::Merged);
    let now = read_by_ids(&mut rw, &[id]).unwrap().remove(0);
    assert_eq!(now.name, "New Name");
    assert_eq!(now.comment, "from other client", "other client's change was lost");
    assert_eq!(now.confirmation("LOTW").unwrap().rcvd, "Yes", "other client's confirmation was lost");
    // an edit with no concurrent change is written directly
    let h2 = fingerprints(&mut rw).unwrap().into_iter().find(|(i, _)| *i == id).unwrap().1;
    let mut l2 = now.clone();
    l2.qth = "Tokyo".into();
    assert_eq!(update_merged(&mut rw, &l2, Some(&now), Some(h2)).unwrap(), EditOutcome::Written);
    delete(&mut rw, id).unwrap();
    assert_eq!(update_merged(&mut rw, &l2, Some(&now), Some(h2)).unwrap(), EditOutcome::Gone);
}

/// A new, empty Log4OM database on a blank server. Uses the throwaway `test_blank`
/// database on the LOCAL test server only.
#[test]
fn create_empty_database() {
    if std::env::var("QL_TEST_DB").is_err() {
        return;
    }
    use mysql::prelude::Queryable;
    let mut s = src();
    s.database = "test_blank".into();
    assert_eq!(s.host, "127.0.0.1", "tests must only touch the local test server");
    {
        // start from a server without it
        let mut c = src().connect(true).unwrap();
        c.query_drop("DROP DATABASE IF EXISTS test_blank").unwrap();
    }
    assert!(s.connect(false).is_err(), "database should not exist yet");
    assert_eq!(s.create_database().unwrap(), CreateOutcome::Created);
    // Same tables and columns, in the same order, as a database Log4OM made.
    let cols = |db: &str| -> Vec<(String, String)> {
        let mut c = src().connect(false).unwrap();
        c.exec(
            "SELECT table_name, column_name FROM information_schema.columns WHERE table_schema = ? ORDER BY table_name, ordinal_position",
            (db,),
        )
        .unwrap()
    };
    let (ours, theirs) = (cols("test_blank"), cols("log4om_test"));
    println!("{} columns", ours.len());
    assert_eq!(ours, theirs);
    let mut c = s.connect(true).unwrap();
    let info: (String, i64) = c.query_first("SELECT programname, dbversion FROM informations").unwrap().unwrap();
    assert_eq!(info, ("LOG4OM2".to_string(), 3));
    assert!(log_is_empty(&mut c).unwrap());
    // QuickLog can use it straight away.
    let q = Qso { call: "ZZ9NEW".into(), start: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap().and_hms_opt(8, 0, 0).unwrap(), band: "20m".into(), mode: "CW".into(), station_call: "9V1ZV".into(), ..Default::default() };
    let id = match insert(&mut c, &q, 180).unwrap() { WriteOutcome::Inserted(i) => i, o => panic!("{o:?}") };
    assert_eq!(read_by_ids(&mut c, &[id]).unwrap()[0].call, "ZZ9NEW");
    assert!(!log_is_empty(&mut c).unwrap());
    // Asking again never touches a database that has a log.
    assert_eq!(s.create_database().unwrap(), CreateOutcome::AlreadyThere(1));
    // A bad name is refused before anything is sent.
    let mut bad = s.clone();
    bad.database = "x`; DROP DATABASE log4om_test; --".into();
    assert!(bad.create_database().is_err());
    c.query_drop("DROP DATABASE test_blank").unwrap();
}
