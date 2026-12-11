//! `l4o-import` — copy a Log4OM logbook into a QuickLog SQLite file (read-only on the source),
//! then verify the copy and write an ADIF export next to it.
//!
//! Usage: l4o-import [--out <log.sqlite>] [--config <Log4OM config.json>] [--cty <cty_wt_mod.dat>]

use anyhow::{bail, Result};
use l4o_import::{default_log4om_config, read_all, source_from_log4om_config};
use logcore::{adif, country::CountryDb, worked::WorkedIndex, Store};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut out = dirs::data_dir().unwrap_or_default().join("QuickLog").join("log.sqlite");
    let mut config = default_log4om_config();
    let mut cty: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next().unwrap_or_default().into(),
            "--config" => config = args.next().unwrap_or_default().into(),
            "--cty" => cty = args.next().map(Into::into),
            _ => bail!("unknown argument {a}"),
        }
    }
    if out.exists() {
        bail!("{} already exists; refusing to overwrite. Pass --out with a new path.", out.display());
    }
    std::fs::create_dir_all(out.parent().unwrap())?;

    let src = source_from_log4om_config(&config)?;
    println!("Reading Log4OM log from {}:{} / {} (read-only)...", src.host, src.port, src.database);
    let t = Instant::now();
    let mut qsos = read_all(&src)?;
    println!("  {} QSOs read in {:.2?}", qsos.len(), t.elapsed());

    let t = Instant::now();
    let mut store = Store::open(&out)?;
    let (ins, skip) = store.insert_many(&mut qsos)?;
    store.set_meta("imported_from", &format!("log4om mysql {}:{}/{}", src.host, src.port, src.database))?;
    println!("  stored {ins} (skipped {skip} duplicates) in {:.2?} -> {}", t.elapsed(), out.display());

    // ---- verification ----
    let t = Instant::now();
    let loaded = store.load_all()?;
    println!("Verify: reloaded {} QSOs in {:.2?}", loaded.len(), t.elapsed());
    let mut by_legacy: std::collections::HashMap<i64, &logcore::Qso> = std::collections::HashMap::new();
    for q in &loaded {
        if let Some(l) = q.legacy_id {
            by_legacy.insert(l, q);
        }
    }
    let mut mismatches = 0;
    for q in &qsos {
        let mut a = q.clone();
        let Some(b) = q.legacy_id.and_then(|l| by_legacy.get(&l)) else {
            mismatches += 1;
            continue;
        };
        a.id = b.id;
        a.confirmations.sort_by(|x, y| x.service.cmp(&y.service));
        let mut b = (*b).clone();
        b.confirmations.sort_by(|x, y| x.service.cmp(&y.service));
        if a != b {
            if mismatches < 5 {
                eprintln!("  mismatch for {} {}", a.call, a.start);
            }
            mismatches += 1;
        }
    }
    println!("  field-by-field mismatches vs source: {mismatches}");

    let t = Instant::now();
    let w = WorkedIndex::build(&loaded);
    println!(
        "  worked-before index: {} QSOs, {} entities ({} confirmed) built in {:.2?}",
        w.total,
        w.entity_count(),
        w.confirmed_entity_count(),
        t.elapsed()
    );

    // ADIF export + re-parse
    let t = Instant::now();
    let text = adif::write_all(&loaded);
    let adi = out.with_extension("adi");
    std::fs::write(&adi, &text)?;
    let back = adif::parse(&text);
    println!("  ADIF export: {} records, {} KB in {:.2?} -> {}", back.len(), text.len() / 1024, t.elapsed(), adi.display());
    let mut adif_bad = 0;
    for (rec, q) in back.into_iter().zip(&loaded) {
        let r = adif::to_qso(rec).unwrap();
        let same = r.call == q.call && r.start == q.start && r.band == q.band && r.mode == q.mode && r.dxcc == q.dxcc && r.rst_sent == q.rst_sent && r.name == q.name;
        if !same {
            if adif_bad < 5 {
                eprintln!("  ADIF round-trip differs: {} {} {} {} vs {} {} {}", q.call, q.start, q.band, q.mode, r.call, r.band, r.mode);
            }
            adif_bad += 1;
        }
    }
    println!("  ADIF round-trip differences: {adif_bad}");

    if let Some(cty) = cty {
        let db = CountryDb::parse(&std::fs::read_to_string(&cty)?);
        let (mut agree, mut differ, mut none) = (0, 0, 0);
        let mut samples = Vec::new();
        for q in &loaded {
            match (db.lookup(&q.call), q.dxcc) {
                (Some(e), Some(d)) if e.dxcc == d => agree += 1,
                (Some(e), Some(d)) => {
                    differ += 1;
                    if samples.len() < 15 {
                        samples.push(format!("{} {} stored={} resolved={}", q.call, q.start.date(), d, e.dxcc));
                    }
                }
                _ => none += 1,
            }
        }
        println!("Country resolver vs Log4OM's stored DXCC: agree {agree}, differ {differ}, unresolved/blank {none}");
        for s in samples {
            println!("    {s}");
        }
    }
    Ok(())
}
