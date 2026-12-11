//! Working with a Log4OM database as the live, shared log: connect, fingerprint rows to find
//! what changed, fetch changed QSOs, and (only when allowed) insert/update/delete with a
//! duplicate check against QSOs other clients may already have logged.

use super::*;

impl Source {
    /// Open a connection. Sessions are read-only unless `writable` is true.
    pub fn connect(&self, writable: bool) -> Result<mysql::Conn> {
        let opts = mysql::OptsBuilder::new()
            .ip_or_hostname(Some(self.host.clone()))
            .tcp_port(self.port)
            .user(Some(self.user.clone()))
            .pass(Some(self.password.clone()))
            .db_name(Some(self.database.clone()))
            .tcp_connect_timeout(Some(std::time::Duration::from_secs(5)))
            .read_timeout(Some(std::time::Duration::from_secs(60)));
        let mut conn = mysql::Conn::new(opts).with_context(|| format!("connecting to {}:{}", self.host, self.port))?;
        conn.query_drop("SET NAMES utf8mb4")?;
        if !writable {
            conn.query_drop("SET SESSION TRANSACTION READ ONLY")?;
        }
        Ok(conn)
    }
}

/// The `log` table's columns, in order. Fetch once and pass to `insert_with` for many inserts.
pub fn log_columns(conn: &mut mysql::Conn) -> Result<Vec<String>> {
    let cols: Vec<String> = conn.query(
        "SELECT column_name FROM information_schema.columns WHERE table_schema = DATABASE() AND table_name = 'log' ORDER BY ordinal_position",
    )?;
    if cols.is_empty() {
        return Err(anyhow!("no Log4OM 'log' table in this database"));
    }
    Ok(cols)
}

pub(crate) fn select_list(cols: &[String]) -> String {
    cols.iter()
        .map(|c| match c.as_str() {
            "qsodate" | "qsoenddate" => format!("DATE_FORMAT(`{c}`, '%Y-%m-%d %H:%i:%s')"),
            _ => format!("CAST(`{c}` AS CHAR)"),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// A cheap fingerprint of every row: (qsoid, CRC32 of all columns). Read-only.
/// Comparing these with the local cache finds new, changed and deleted QSOs without
/// downloading the whole log.
pub fn fingerprints(conn: &mut mysql::Conn) -> Result<Vec<(i64, u32)>> {
    let cols = log_columns(conn)?;
    let all = cols.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(",");
    Ok(conn.query(format!("SELECT qsoid, CRC32(CONCAT_WS('|', {all})) FROM log"))?)
}

/// Fetch specific QSOs by Log4OM id. Read-only.
pub fn read_by_ids(conn: &mut mysql::Conn, ids: &[i64]) -> Result<Vec<Qso>> {
    let cols = log_columns(conn)?;
    let mut out = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let list = chunk.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let rows: Vec<mysql::Row> = conn.query(format!("SELECT {} FROM log WHERE qsoid IN ({list})", select_list(&cols)))?;
        for r in rows {
            out.push(row_to_qso(&cols, r)?);
        }
    }
    Ok(out)
}

/// Look for the same contact already logged by another client: same call and band,
/// same kind of mode (CW / phone / digital), start time within `window_secs`.
pub fn find_duplicate(conn: &mut mysql::Conn, q: &Qso, window_secs: i64) -> Result<Option<i64>> {
    let fmt = |t: NaiveDateTime| t.format("%Y-%m-%d %H:%M:%S").to_string();
    let from = fmt(q.start - chrono::Duration::seconds(window_secs));
    let to = fmt(q.start + chrono::Duration::seconds(window_secs));
    let rows: Vec<(i64, String)> = conn.exec(
        "SELECT qsoid, mode FROM log WHERE callsign = ? AND band = ? AND qsodate BETWEEN ? AND ?",
        (q.call.as_str(), q.band.as_str(), from.as_str(), to.as_str()),
    )?;
    let class = logcore::model::ModeClass::of(&q.mode);
    Ok(rows.into_iter().find(|(_, m)| logcore::model::ModeClass::of(m) == class).map(|(id, _)| id))
}

/// Log4OM's id format: UTC timestamp yyyyMMddHHmmssfff.
pub fn new_qsoid() -> i64 {
    chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string().parse().unwrap_or(0)
}

fn confirmations_json(q: &Qso) -> String {
    let mut v = Vec::new();
    for svc in ["QSL", "EQSL", "LOTW", "QRZCOM", "HAMQTH", "HRDLOG", "CLUBLOG"] {
        let c = q.confirmation(svc).cloned().unwrap_or_default();
        let or = |s: &str, d: &str| if s.is_empty() { d.to_string() } else { s.to_string() };
        let mut o = serde_json::json!({
            "CT": svc,
            "S": or(&c.sent, "No"),
            "R": or(&c.rcvd, "No"),
            "SV": or(&c.via, "Electronic"),
            "RV": "Electronic",
        });
        if let Some(d) = &c.sent_date {
            o["SD"] = d.clone().into();
        }
        if let Some(d) = &c.rcvd_date {
            o["RD"] = d.clone().into();
        }
        v.push(o);
    }
    Value::Array(v).to_string()
}

fn references_json(q: &Qso, mine: bool) -> String {
    let v: Vec<Value> = q
        .references
        .iter()
        .filter(|r| r.mine == mine)
        .map(|r| serde_json::json!({"AC": r.award, "R": r.reference, "G": r.group, "SUB": [], "GRA": []}))
        .collect();
    Value::Array(v).to_string()
}

/// Column → value for writing a QSO in Log4OM's format.
/// The log table's nickname column, if this Log4OM database has one.
pub(crate) fn nick_col(cols: &[String]) -> Option<&String> {
    cols.iter().find(|c| c.to_ascii_lowercase().contains("nick"))
}

fn row_values(q: &Qso, qsoid: i64, cols: &[String]) -> Vec<(String, mysql::Value)> {
    use mysql::Value as V;
    let s = |x: &str| V::from(x.to_string());
    let f = |x: Option<f64>| x.map(V::from).unwrap_or(V::NULL);
    let i = |x: Option<u32>| x.map(|n| V::from(n as i64)).unwrap_or(V::NULL);
    let ts = |t: NaiveDateTime| V::from(t.format("%Y-%m-%d %H:%M:%S").to_string());
    let mut v: Vec<(String, V)> = vec![
        ("qsoid".into(), V::from(qsoid)),
        ("callsign".into(), s(&q.call)),
        ("band".into(), s(&q.band)),
        ("mode".into(), s(&q.mode)),
        ("qsodate".into(), ts(q.start)),
        ("qsoenddate".into(), q.end.map(ts).unwrap_or(V::NULL)),
        ("freq".into(), V::from(q.freq_khz.unwrap_or(0.0))),
        ("freqrx".into(), V::from(q.freq_rx_khz.or(q.freq_khz).unwrap_or(0.0))),
        ("rstsent".into(), s(&q.rst_sent)),
        ("rstrcvd".into(), s(&q.rst_rcvd)),
        ("name".into(), s(&q.name)),
        ("qth".into(), s(&q.qth)),
        ("gridsquare".into(), s(&q.grid)),
        ("country".into(), s(&q.country)),
        ("dxcc".into(), V::from(q.dxcc.unwrap_or(0) as i64)),
        ("cqzone".into(), i(q.cqz)),
        ("ituzone".into(), i(q.ituz)),
        ("cont".into(), s(&q.cont)),
        ("state".into(), s(&q.state)),
        ("txpwr".into(), f(q.tx_pwr)),
        ("comment".into(), s(&q.comment)),
        ("notes".into(), s(&q.notes)),
        ("stationcallsign".into(), s(&q.station_call)),
        ("operator".into(), s(&q.operator)),
        ("mygridsquare".into(), s(&q.my_grid)),
        ("qsoconfirmations".into(), s(&confirmations_json(q))),
        ("contactreferences".into(), s(&references_json(q, false))),
        ("myreferences".into(), s(&references_json(q, true))),
        ("programid".into(), s("QUICKLOG")),
        ("programversion".into(), s(env!("CARGO_PKG_VERSION"))),
    ];
    for (col, adif) in EXTRA_MAP {
        if adif.starts_with("APP_L4O_") || *col == "qsorandom" {
            continue;
        }
        if let Some(val) = q.extra.get(*adif) {
            v.push(((*col).to_string(), s(val)));
        }
    }
    if let (Some(col), Some(val)) = (nick_col(cols), q.extra.get(logcore::model::NICKNAME)) {
        v.push((col.clone(), s(val)));
    }
    v
}

/// What happened when a QSO was written.
#[derive(Debug, Clone, PartialEq)]
pub enum WriteOutcome {
    Inserted(i64),
    /// Another client already logged it; nothing was written.
    Duplicate(i64),
}

/// Insert a QSO unless a duplicate exists. Needs a writable connection.
pub fn insert(conn: &mut mysql::Conn, q: &Qso, window_secs: i64) -> Result<WriteOutcome> {
    let log_cols = log_columns(conn)?;
    insert_with(conn, &log_cols, q, window_secs)
}

/// `insert` with the table's columns already known (from `log_columns`).
pub fn insert_with(conn: &mut mysql::Conn, log_cols: &[String], q: &Qso, window_secs: i64) -> Result<WriteOutcome> {
    if let Some(id) = find_duplicate(conn, q, window_secs)? {
        return Ok(WriteOutcome::Duplicate(id));
    }
    let mut qsoid = new_qsoid();
    for _ in 0..5 {
        let vals = row_values(q, qsoid, log_cols);
        let cols = vals.iter().map(|(c, _)| format!("`{c}`")).collect::<Vec<_>>().join(",");
        let marks = vec!["?"; vals.len()].join(",");
        let params: Vec<mysql::Value> = vals.into_iter().map(|(_, v)| v).collect();
        match conn.exec_drop(format!("INSERT INTO log ({cols}) VALUES ({marks})"), params) {
            Ok(()) => {
                // Another client may have logged the same QSO in the same instant. Check
                // again now that ours is in; if theirs is older, keep theirs and drop ours.
                let class = logcore::model::ModeClass::of(&q.mode);
                let fmt = |t: NaiveDateTime| t.format("%Y-%m-%d %H:%M:%S").to_string();
                let rows: Vec<(i64, String)> = conn.exec(
                    "SELECT qsoid, mode FROM log WHERE callsign = ? AND band = ? AND qsodate BETWEEN ? AND ? AND qsoid <> ?",
                    (
                        q.call.as_str(),
                        q.band.as_str(),
                        fmt(q.start - chrono::Duration::seconds(window_secs)),
                        fmt(q.start + chrono::Duration::seconds(window_secs)),
                        qsoid,
                    ),
                )?;
                if let Some((other, _)) = rows.into_iter().filter(|(_, m)| logcore::model::ModeClass::of(m) == class).min_by_key(|(id, _)| *id) {
                    if other < qsoid {
                        conn.exec_drop("DELETE FROM log WHERE qsoid = ?", (qsoid,))?;
                        return Ok(WriteOutcome::Duplicate(other));
                    }
                }
                return Ok(WriteOutcome::Inserted(qsoid));
            }
            Err(mysql::Error::MySqlError(e)) if e.code == 1062 => {
                // Same call/band/mode/time already there (primary key) → duplicate.
                if let Some(id) = find_duplicate(conn, q, 0)? {
                    return Ok(WriteOutcome::Duplicate(id));
                }
                qsoid += 1; // id clash with another client in the same millisecond
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(anyhow!("could not allocate a unique qsoid"))
}

/// Outcome of writing back an edit.
#[derive(Debug, Clone, PartialEq)]
pub enum EditOutcome {
    /// Nobody else changed the row: written as is.
    Written,
    /// Another client changed it meanwhile: their changes were kept and ours applied on top.
    Merged,
    /// The QSO was deleted on the server meanwhile: nothing written.
    Gone,
}

/// Write back an edit safely when other clients may be editing too: the row is locked
/// (by its unique qsoid) while we compare its fingerprint with the one our edit started
/// from; if it changed, the two edits are merged field by field.
pub fn update_merged(conn: &mut mysql::Conn, local: &Qso, base: Option<&Qso>, base_hash: Option<u32>) -> Result<EditOutcome> {
    let id = local.legacy_id.ok_or_else(|| anyhow!("QSO has no server id"))?;
    let cols = log_columns(conn)?;
    let all = cols.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(",");
    let mut tx = conn.start_transaction(mysql::TxOpts::default())?;
    let now: Option<u32> = tx.exec_first(format!("SELECT CRC32(CONCAT_WS('|', {all})) FROM log WHERE qsoid = ? FOR UPDATE"), (id,))?;
    let Some(now) = now else {
        tx.rollback()?;
        return Ok(EditOutcome::Gone);
    };
    let (to_write, outcome) = match (base, base_hash) {
        (Some(b), Some(bh)) if bh != now => {
            let rows: Vec<mysql::Row> = tx.exec(format!("SELECT {} FROM log WHERE qsoid = ?", select_list(&cols)), (id,))?;
            let server = rows.into_iter().next().map(|r| row_to_qso(&cols, r)).transpose()?.ok_or_else(|| anyhow!("row vanished"))?;
            (logcore::model::merge3(&server, b, local), EditOutcome::Merged)
        }
        _ => (local.clone(), EditOutcome::Written),
    };
    let vals: Vec<(String, mysql::Value)> = row_values(&to_write, id, &cols).into_iter().filter(|(c, _)| c != "qsoid").collect();
    let set = vals.iter().map(|(c, _)| format!("`{c}` = ?")).collect::<Vec<_>>().join(",");
    let mut params: Vec<mysql::Value> = vals.into_iter().map(|(_, v)| v).collect();
    params.push(id.into());
    tx.exec_drop(format!("UPDATE log SET {set} WHERE qsoid = ?"), params)?;
    tx.commit()?;
    Ok(outcome)
}

/// Update an existing QSO (matched by qsoid). Needs a writable connection.
pub fn update(conn: &mut mysql::Conn, q: &Qso) -> Result<()> {
    let id = q.legacy_id.ok_or_else(|| anyhow!("QSO has no server id"))?;
    let cols = log_columns(conn)?;
    let vals: Vec<(String, mysql::Value)> = row_values(q, id, &cols).into_iter().filter(|(c, _)| c != "qsoid").collect();
    let set = vals.iter().map(|(c, _)| format!("`{c}` = ?")).collect::<Vec<_>>().join(",");
    let mut params: Vec<mysql::Value> = vals.into_iter().map(|(_, v)| v).collect();
    params.push(id.into());
    conn.exec_drop(format!("UPDATE log SET {set} WHERE qsoid = ?"), params)?;
    Ok(())
}

/// Delete a QSO by qsoid. Needs a writable connection.
pub fn delete(conn: &mut mysql::Conn, qsoid: i64) -> Result<()> {
    conn.exec_drop("DELETE FROM log WHERE qsoid = ?", (qsoid,))?;
    Ok(())
}

pub(crate) fn row_to_qso(cols: &[String], row: mysql::Row) -> Result<Qso> {
    let idx = |name: &str| cols.iter().position(|c| c.eq_ignore_ascii_case(name));
    let vals: Vec<Option<String>> = (0..cols.len()).map(|i| row.get_opt(i).and_then(|r| r.ok()).flatten()).collect();
    let g = |name: &str| idx(name).map(|i| vals[i].clone()).unwrap_or(None);
    let mut q = Qso {
        legacy_id: g("qsoid").and_then(|v| v.parse().ok()),
        call: s(&g("callsign")).to_ascii_uppercase(),
        start: ts(&g("qsodate")).ok_or_else(|| anyhow!("QSO without date"))?,
        end: ts(&g("qsoenddate")),
        band: s(&g("band")).to_ascii_lowercase(),
        mode: s(&g("mode")).to_ascii_uppercase(),
        freq_khz: num(&g("freq")),
        freq_rx_khz: num(&g("freqrx")),
        rst_sent: s(&g("rstsent")),
        rst_rcvd: s(&g("rstrcvd")),
        name: s(&g("name")),
        qth: s(&g("qth")),
        grid: s(&g("gridsquare")),
        country: s(&g("country")),
        dxcc: int(&g("dxcc")).filter(|d| *d > 0),
        cqz: int(&g("cqzone")).filter(|d| *d > 0),
        ituz: int(&g("ituzone")).filter(|d| *d > 0),
        cont: s(&g("cont")),
        state: s(&g("state")),
        tx_pwr: num(&g("txpwr")),
        comment: s(&g("comment")),
        notes: s(&g("notes")),
        station_call: s(&g("stationcallsign")),
        operator: s(&g("operator")),
        my_grid: s(&g("mygridsquare")),
        confirmations: confirmations(&s(&g("qsoconfirmations"))),
        ..Default::default()
    };
    q.references = references(&s(&g("contactreferences")), false);
    q.references.extend(references(&s(&g("myreferences")), true));
    for (col, adif) in EXTRA_MAP {
        if TYPED.contains(col) {
            continue;
        }
        let v = clean_num(&s(&g(col)));
        if !v.is_empty() && v != "[]" && v != "{}" {
            q.extra.insert((*adif).to_string(), v);
        }
    }
    if let Some(col) = nick_col(cols) {
        let v = s(&g(col));
        if !v.is_empty() {
            q.extra.insert(logcore::model::NICKNAME.into(), v);
        }
    }
    // SWL/QSO_RANDOM: keep only meaningful flags.
    if q.extra.get("SWL").map(|v| v == "0").unwrap_or(false) {
        q.extra.remove("SWL");
    }
    if q.extra.get("QSO_RANDOM").map(|v| v == "1").unwrap_or(false) {
        q.extra.remove("QSO_RANDOM");
    }
    Ok(q)
}
