use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Confirmation / upload services. Stored as their code string.
/// Extra-field key for the operator's nickname (no standard ADIF field for it).
pub const NICKNAME: &str = "APP_QUICKLOG_NICKNAME";

pub mod service {
    pub const QSL: &str = "QSL";
    pub const EQSL: &str = "EQSL";
    pub const LOTW: &str = "LOTW";
    pub const QRZCOM: &str = "QRZCOM";
    pub const HAMQTH: &str = "HAMQTH";
    pub const HRDLOG: &str = "HRDLOG";
    pub const CLUBLOG: &str = "CLUBLOG";
    pub const ALL: [&str; 7] = [QSL, EQSL, LOTW, QRZCOM, HAMQTH, HRDLOG, CLUBLOG];
}

/// One contact. Common fields are typed; any other ADIF field lives in `extra`
/// (keys are upper-case ADIF field names).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Qso {
    pub id: Option<i64>,
    /// Log4OM's `qsoid`, kept so a re-import never duplicates.
    pub legacy_id: Option<i64>,
    pub call: String,
    /// Start time, UTC.
    pub start: NaiveDateTime,
    pub end: Option<NaiveDateTime>,
    pub band: String,
    /// Mode as the operator sees it (FT8, FT4, CW, USB, LSB, SSB, ...).
    pub mode: String,
    pub submode: String,
    pub freq_khz: Option<f64>,
    pub freq_rx_khz: Option<f64>,
    pub rst_sent: String,
    pub rst_rcvd: String,
    pub name: String,
    pub qth: String,
    pub grid: String,
    pub country: String,
    pub dxcc: Option<u32>,
    pub cqz: Option<u32>,
    pub ituz: Option<u32>,
    pub cont: String,
    pub state: String,
    pub tx_pwr: Option<f64>,
    pub comment: String,
    pub notes: String,
    pub station_call: String,
    pub operator: String,
    pub my_grid: String,
    pub extra: BTreeMap<String, String>,
    pub confirmations: Vec<Confirmation>,
    pub references: Vec<Reference>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Confirmation {
    /// One of [`service`] codes.
    pub service: String,
    /// Yes / No / Requested / Queued / Invalid / Modified
    pub sent: String,
    pub sent_date: Option<String>,
    pub rcvd: String,
    pub rcvd_date: Option<String>,
    /// Bureau / Direct / Electronic
    pub via: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Reference {
    /// false = the other station's reference, true = my own (e.g. my SOTA summit).
    pub mine: bool,
    pub award: String,
    pub reference: String,
    pub group: String,
}

impl Qso {
    pub fn confirmation(&self, service: &str) -> Option<&Confirmation> {
        self.confirmations.iter().find(|c| c.service == service)
    }

    pub fn confirmation_mut(&mut self, service: &str) -> &mut Confirmation {
        if let Some(i) = self.confirmations.iter().position(|c| c.service == service) {
            return &mut self.confirmations[i];
        }
        self.confirmations.push(Confirmation {
            service: service.to_string(),
            sent: "No".into(),
            rcvd: "No".into(),
            ..Default::default()
        });
        self.confirmations.last_mut().unwrap()
    }

    /// Confirmed by paper QSL or LoTW (what DXCC accepts).
    pub fn is_confirmed(&self) -> bool {
        self.confirmations
            .iter()
            .any(|c| (c.service == service::LOTW || c.service == service::QSL) && c.rcvd == "Yes")
    }

    /// Mode class used for worked-before grouping.
    pub fn mode_class(&self) -> ModeClass {
        ModeClass::of(&self.mode)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModeClass {
    Cw,
    Phone,
    Digital,
}

impl ModeClass {
    pub fn of(mode: &str) -> ModeClass {
        match mode.to_ascii_uppercase().as_str() {
            "CW" => ModeClass::Cw,
            "SSB" | "USB" | "LSB" | "AM" | "FM" | "DIGITALVOICE" | "C4FM" | "DSTAR" => ModeClass::Phone,
            _ => ModeClass::Digital,
        }
    }
    pub fn bit(self) -> u8 {
        match self {
            ModeClass::Cw => 1,
            ModeClass::Phone => 2,
            ModeClass::Digital => 4,
        }
    }
}

/// 3-way merge for concurrent edits: start from the server's current version and apply
/// only the fields this client changed (local differs from the base it started from).
/// Extra ADIF fields are merged key by key.
pub fn merge3(server: &Qso, base: &Qso, local: &Qso) -> Qso {
    use serde_json::Value;
    let s = serde_json::to_value(server).unwrap_or(Value::Null);
    let b = serde_json::to_value(base).unwrap_or(Value::Null);
    let l = serde_json::to_value(local).unwrap_or(Value::Null);
    let (Value::Object(mut out), Value::Object(b), Value::Object(l)) = (s, b, l) else { return local.clone() };
    for (k, lv) in &l {
        if k == "id" || k == "legacy_id" {
            continue;
        }
        if k == "extra" {
            let (bo, lo) = (b.get(k).and_then(|v| v.as_object()).cloned().unwrap_or_default(), lv.as_object().cloned().unwrap_or_default());
            let so = out.entry(k.clone()).or_insert(Value::Object(Default::default()));
            if let Value::Object(so) = so {
                for key in bo.keys().chain(lo.keys()) {
                    if bo.get(key) != lo.get(key) {
                        match lo.get(key) {
                            Some(v) => {
                                so.insert(key.clone(), v.clone());
                            }
                            None => {
                                so.remove(key);
                            }
                        }
                    }
                }
            }
            continue;
        }
        if b.get(k) != Some(lv) {
            out.insert(k.clone(), lv.clone());
        }
    }
    let mut q: Qso = serde_json::from_value(Value::Object(out)).unwrap_or_else(|_| local.clone());
    q.id = local.id;
    q.legacy_id = server.legacy_id.or(local.legacy_id);
    q
}

#[cfg(test)]
mod merge_tests {
    use super::*;
    #[test]
    fn three_way() {
        let mut base = Qso { call: "JA1ABC".into(), name: "Taro".into(), ..Default::default() };
        base.confirmation_mut("LOTW").rcvd = "No".into();
        // we fixed the name; another client marked LoTW received meanwhile
        let mut local = base.clone();
        local.name = "Taro Yamada".into();
        let mut server = base.clone();
        server.confirmation_mut("LOTW").rcvd = "Yes".into();
        server.extra.insert("SRX".into(), "12".into());
        let m = merge3(&server, &base, &local);
        assert_eq!(m.name, "Taro Yamada");
        assert_eq!(m.confirmation("LOTW").unwrap().rcvd, "Yes");
        assert_eq!(m.extra.get("SRX").map(String::as_str), Some("12"));
    }
}
