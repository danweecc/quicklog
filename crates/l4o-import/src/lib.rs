//! Read-only import of a Log4OM NextGen logbook (MySQL/MariaDB) into the QuickLog store.
//!
//! Only SELECT statements are issued, inside a `START TRANSACTION READ ONLY`, so the
//! source database is never modified.

use anyhow::{anyhow, Context, Result};
use chrono::NaiveDateTime;
use logcore::{Confirmation, Qso, Reference};
use mysql::prelude::Queryable;
use serde_json::Value;
use std::path::{Path, PathBuf};

mod db;
mod schema;
pub use db::*;
pub use schema::*;

/// Connection details for the Log4OM database.
#[derive(Clone, Debug)]
pub struct Source {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: String,
}

/// Log4OM's user configuration file.
pub fn default_log4om_config() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("Log4OM2").join("user").join("config.json")
}

/// Read the active profile's database settings from Log4OM's config.json.
pub fn source_from_log4om_config(path: &Path) -> Result<Source> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let running = v["RunningConfigurationId"].as_str().unwrap_or("");
    let profiles = v["UserConfigs"].as_array().ok_or_else(|| anyhow!("no UserConfigs"))?;
    let p = profiles
        .iter()
        .find(|p| p["ConfigurationId"].as_str() == Some(running))
        .or_else(|| profiles.first())
        .ok_or_else(|| anyhow!("no profile"))?;
    let db = &p["DbConfiguration"];
    // DatabaseType: 1 SQLite, 2 MySQL, 3 MariaDB
    if db["DatabaseType"].as_i64() == Some(1) {
        return Err(anyhow!("this Log4OM profile uses SQLite; MySQL/MariaDB import only for now"));
    }
    Ok(Source {
        host: db["Address"].as_str().unwrap_or("localhost").into(),
        port: db["Port"].as_u64().unwrap_or(3306) as u16,
        user: db["User"].as_str().unwrap_or("").into(),
        password: db["Password"].as_str().unwrap_or("").into(),
        database: db["DatabaseName"].as_str().unwrap_or("log4om2").into(),
    })
}

/// Columns mapped to typed QSO fields; everything else goes to `extra` via EXTRA_MAP.
const TYPED: &[&str] = &[
    "qsoid", "callsign", "band", "mode", "qsodate", "qsoenddate", "freq", "freqrx", "rstsent", "rstrcvd",
    "name", "qth", "gridsquare", "country", "dxcc", "cqzone", "ituzone", "cont", "state", "txpwr", "comment",
    "notes", "stationcallsign", "operator", "mygridsquare", "qsoconfirmations", "contactreferences",
    "myreferences",
];

/// Log4OM column → ADIF field name for the remaining columns worth keeping.
const EXTRA_MAP: &[(&str, &str)] = &[
    ("address", "ADDRESS"), ("arrlsect", "ARRL_SECT"), ("age", "AGE"), ("aindex", "A_INDEX"),
    ("antaz", "ANT_AZ"), ("antel", "ANT_EL"), ("antpath", "ANT_PATH"), ("antenna", "MY_ANTENNA"),
    ("bandrx", "BAND_RX"), ("callsignurl", "WEB"), ("class", "CLASS"), ("cnty", "CNTY"),
    ("contactedop", "CONTACTED_OP"), ("contestid", "CONTEST_ID"), ("distance", "DISTANCE"),
    ("email", "EMAIL"), ("eqcall", "EQ_CALL"), ("kindex", "K_INDEX"), ("maxbursts", "MAX_BURSTS"),
    ("msshower", "MS_SHOWER"), ("mydxcc", "MY_DXCC"), ("mycity", "MY_CITY"), ("mycnty", "MY_CNTY"),
    ("mycountry", "MY_COUNTRY"), ("mycqzone", "MY_CQ_ZONE"), ("myituZone", "MY_ITU_ZONE"),
    ("myname", "MY_NAME"), ("mypostalcode", "MY_POSTAL_CODE"), ("myrig", "MY_RIG"), ("mysig", "MY_SIG"),
    ("mysiginfo", "MY_SIG_INFO"), ("mystate", "MY_STATE"), ("mystreet", "MY_STREET"),
    ("nrbursts", "NR_BURSTS"), ("nrpings", "NR_PINGS"), ("ownercallsign", "OWNER_CALLSIGN"),
    ("pfx", "PFX"), ("precedence", "PRECEDENCE"), ("propmode", "PROP_MODE"), ("qslmsg", "QSLMSG"),
    ("qslvia", "QSL_VIA"), ("qsocomplete", "QSO_COMPLETE"), ("region", "REGION"), ("rxpwr", "RX_PWR"),
    ("satmode", "SAT_MODE"), ("satname", "SAT_NAME"), ("sfi", "SFI"), ("sig", "SIG"),
    ("siginfo", "SIG_INFO"), ("srx", "SRX"), ("srxstring", "SRX_STRING"), ("stx", "STX"),
    ("stxstring", "STX_STRING"), ("swl", "SWL"), ("sunspots", "APP_L4O_SUNSPOTS"),
    ("mufday", "APP_L4O_MUF"), ("reliability", "APP_L4O_RELIABILITY"),
    ("signaltonoiseratio", "APP_L4O_SNR"), ("lat", "APP_L4O_LAT"), ("lon", "APP_L4O_LON"),
    ("mylat", "APP_L4O_MYLAT"), ("mylon", "APP_L4O_MYLON"),
    ("contactassociations", "APP_L4O_ASSOCIATIONS"), ("myassociations", "APP_L4O_MYASSOCIATIONS"),
    ("qsorandom", "QSO_RANDOM"),
];

/// "100.000" → "100", "0.000" → "" (Log4OM stores 0 for "unknown").
fn clean_num(s: &str) -> String {
    if !s.contains('.') && s.parse::<f64>().is_err() {
        return s.to_string();
    }
    match s.parse::<f64>() {
        Ok(v) if v == 0.0 => String::new(),
        Ok(_) if s.contains('.') => s.trim_end_matches('0').trim_end_matches('.').to_string(),
        _ => s.to_string(),
    }
}

fn s(v: &Option<String>) -> String {
    v.clone().unwrap_or_default().trim().to_string()
}

fn ts(v: &Option<String>) -> Option<NaiveDateTime> {
    v.as_deref().and_then(|t| NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S").ok())
}

fn num(v: &Option<String>) -> Option<f64> {
    v.as_deref().and_then(|t| t.trim().parse().ok()).filter(|f: &f64| *f != 0.0)
}

fn int(v: &Option<String>) -> Option<u32> {
    v.as_deref().and_then(|t| t.trim().parse::<f64>().ok()).map(|f| f as u32)
}

fn confirmations(json: &str) -> Vec<Confirmation> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return vec![] };
    items
        .iter()
        .filter_map(|c| {
            let st = |k: &str| c[k].as_str().map(str::to_string);
            Some(Confirmation {
                service: st("CT")?,
                sent: st("S").unwrap_or_else(|| "No".into()),
                sent_date: st("SD"),
                rcvd: st("R").unwrap_or_else(|| "No".into()),
                rcvd_date: st("RD"),
                via: st("SV").unwrap_or_default(),
            })
        })
        .collect()
}

fn references(json: &str, mine: bool) -> Vec<Reference> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return vec![] };
    items
        .iter()
        .filter_map(|r| {
            Some(Reference {
                mine,
                award: r["AC"].as_str()?.to_string(),
                reference: r["R"].as_str()?.to_string(),
                group: r["G"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// Read every QSO from the Log4OM database. Read-only.
pub fn read_all(src: &Source) -> Result<Vec<Qso>> {
    let mut conn = src.connect(false)?;
    conn.query_drop("START TRANSACTION READ ONLY")?;
    let cols = db::log_columns(&mut conn)?;
    let rows: Vec<mysql::Row> = conn.query(format!("SELECT {} FROM log", db::select_list(&cols)))?;
    conn.query_drop("ROLLBACK")?;
    rows.into_iter().map(|r| db::row_to_qso(&cols, r)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parsing_helpers() {
        assert_eq!(clean_num("100.000"), "100");
        assert_eq!(clean_num("0.000"), "");
        assert_eq!(clean_num("14027.250"), "14027.25");
        assert_eq!(clean_num("FN31pr"), "FN31pr");
        let c = confirmations(r#"[{"CT":"LOTW","S":"Yes","R":"No","SV":"Electronic","RV":"Electronic","SD":"2026-11-27T00:00:00Z"}]"#);
        assert_eq!(c[0].service, "LOTW");
        assert_eq!(c[0].sent_date.as_deref(), Some("2026-11-27T00:00:00Z"));
        let r = references(r#"[{"AC":"DXCC","R":"35","G":"OC","SUB":[],"GRA":[]}]"#, false);
        assert_eq!(r[0].reference, "35");
    }
}
