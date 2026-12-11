//! In-memory worked-before index. Built once from the log (milliseconds for tens of
//! thousands of QSOs) and updated on every insert, so lookups never touch the database.

use crate::band::band_index;
use crate::model::{ModeClass, Qso};
use chrono::NaiveDateTime;
use std::collections::HashMap;

/// Bit for (band, mode class) in a u64 slot mask: band index * 3 + mode bit position.
fn slot(band: &str, mode: ModeClass) -> Option<u64> {
    let b = band_index(band)?;
    let m = match mode {
        ModeClass::Cw => 0,
        ModeClass::Phone => 1,
        ModeClass::Digital => 2,
    };
    let bit = b * 3 + m;
    (bit < 64).then(|| 1u64 << bit)
}

#[derive(Clone, Debug, Default)]
pub struct CallStat {
    pub count: u32,
    pub worked: u64,
    pub confirmed: u64,
    pub last: Option<NaiveDateTime>,
    pub last_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct EntityStat {
    pub count: u32,
    pub worked: u64,
    pub confirmed: u64,
}

/// What a prospective contact would be worth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Entity never worked.
    NewEntity,
    /// Entity worked, but not on this band.
    NewBand,
    /// Entity worked on this band, but not in this mode class.
    NewMode,
    /// Entity worked on this band+mode but never confirmed there.
    Unconfirmed,
    /// Nothing new for the entity; this exact call not worked on band+mode yet.
    NewCall,
    /// This call already worked on this band and mode (dupe).
    Dupe,
    /// Entity unknown (call didn't resolve).
    Unknown,
}

impl Need {
    pub fn label(self) -> &'static str {
        match self {
            Need::NewEntity => "NEW ONE",
            Need::NewBand => "New band",
            Need::NewMode => "New mode",
            Need::Unconfirmed => "Not confirmed",
            Need::NewCall => "New call",
            Need::Dupe => "Worked",
            Need::Unknown => "",
        }
    }
}

#[derive(Default)]
pub struct WorkedIndex {
    calls: HashMap<String, CallStat>,
    entities: HashMap<u32, EntityStat>,
    pub total: u32,
}

fn base_call(call: &str) -> String {
    // Group W1AW/P, VK9X/W1AW etc. under the longest part (the home call).
    let c = call.trim().to_ascii_uppercase();
    c.split('/').max_by_key(|p| p.len()).unwrap_or("").to_string()
}

impl WorkedIndex {
    pub fn build<'a>(qsos: impl IntoIterator<Item = &'a Qso>) -> WorkedIndex {
        let mut w = WorkedIndex::default();
        for q in qsos {
            w.add(q);
        }
        w
    }

    pub fn add(&mut self, q: &Qso) {
        self.total += 1;
        let s = slot(&q.band, q.mode_class()).unwrap_or(0);
        let conf = q.is_confirmed();
        let c = self.calls.entry(base_call(&q.call)).or_default();
        c.count += 1;
        c.worked |= s;
        if conf {
            c.confirmed |= s;
        }
        if c.last.is_none_or(|l| q.start > l) {
            c.last = Some(q.start);
            if !q.name.is_empty() {
                c.last_name = q.name.clone();
            }
        } else if c.last_name.is_empty() && !q.name.is_empty() {
            c.last_name = q.name.clone();
        }
        if let Some(d) = q.dxcc.filter(|d| *d > 0) {
            let e = self.entities.entry(d).or_default();
            e.count += 1;
            e.worked |= s;
            if conf {
                e.confirmed |= s;
            }
        }
    }

    /// Rebuild after edits/deletes (cheap enough to do wholesale).
    pub fn rebuild<'a>(&mut self, qsos: impl IntoIterator<Item = &'a Qso>) {
        *self = WorkedIndex::build(qsos);
    }

    pub fn call(&self, call: &str) -> Option<&CallStat> {
        self.calls.get(&base_call(call))
    }

    pub fn entity(&self, dxcc: u32) -> Option<&EntityStat> {
        self.entities.get(&dxcc)
    }

    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    pub fn confirmed_entity_count(&self) -> usize {
        self.entities.values().filter(|e| e.confirmed != 0).count()
    }

    pub fn need(&self, call: &str, dxcc: Option<u32>, band: &str, mode: &str) -> Need {
        let mc = ModeClass::of(mode);
        let s = slot(band, mc).unwrap_or(0);
        if let Some(c) = self.call(call) {
            if s != 0 && c.worked & s != 0 {
                return Need::Dupe;
            }
        }
        let Some(d) = dxcc.filter(|d| *d > 0) else { return Need::Unknown };
        let Some(e) = self.entities.get(&d) else { return Need::NewEntity };
        let band_mask = band_index(band).map(|b| 0b111u64 << (b * 3)).unwrap_or(0);
        if band_mask != 0 && e.worked & band_mask == 0 {
            return Need::NewBand;
        }
        if s != 0 && e.worked & s == 0 {
            return Need::NewMode;
        }
        if s != 0 && e.confirmed & s == 0 {
            return Need::Unconfirmed;
        }
        Need::NewCall
    }

    /// Per-band status for a mask: for each band index → (worked, confirmed) in any mode class.
    pub fn band_grid(mask_worked: u64, mask_conf: u64, band: &str) -> (bool, bool, [(bool, bool); 3]) {
        let Some(b) = band_index(band) else { return (false, false, [(false, false); 3]) };
        let mut per = [(false, false); 3];
        for (m, p) in per.iter_mut().enumerate() {
            let bit = 1u64 << (b * 3 + m);
            *p = (mask_worked & bit != 0, mask_conf & bit != 0);
        }
        (per.iter().any(|p| p.0), per.iter().any(|p| p.1), per)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn q(call: &str, dxcc: u32, band: &str, mode: &str, lotw: bool) -> Qso {
        let mut q = Qso {
            call: call.into(),
            dxcc: Some(dxcc),
            band: band.into(),
            mode: mode.into(),
            start: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap(),
            ..Default::default()
        };
        if lotw {
            q.confirmation_mut("LOTW").rcvd = "Yes".into();
        }
        q
    }

    #[test]
    fn needs() {
        let log = vec![q("VK9XY", 35, "20m", "CW", false), q("JA1ABC", 339, "20m", "FT8", true)];
        let w = WorkedIndex::build(&log);
        assert_eq!(w.need("VK9XY", Some(35), "20m", "CW"), Need::Dupe);
        assert_eq!(w.need("VK9XY/P", Some(35), "20m", "CW"), Need::Dupe);
        assert_eq!(w.need("VK9AA", Some(35), "20m", "CW"), Need::Unconfirmed);
        assert_eq!(w.need("VK9AA", Some(35), "40m", "CW"), Need::NewBand);
        assert_eq!(w.need("VK9AA", Some(35), "20m", "USB"), Need::NewMode);
        assert_eq!(w.need("JA2XYZ", Some(339), "20m", "FT4"), Need::NewCall);
        assert_eq!(w.need("3Y0J", Some(24), "20m", "CW"), Need::NewEntity);
        assert_eq!(w.entity_count(), 2);
        assert_eq!(w.confirmed_entity_count(), 1);
    }
}
