// Embeds the app icon in QuickLog.exe so Explorer, shortcuts and the taskbar show it
// (the Mac app bundle gets its icon from scripts/macos-app.sh), and stamps the build with
// the git commit and date for the title bar and the About window.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/quicklog.rc");
    println!("cargo:rerun-if-changed=assets/quicklog.ico");
    stamp_build();
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/quicklog.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn stamp_build() {
    // A build from a `git archive` copy has no repository: the caller passes the commit in
    // QUICKLOG_GIT_COMMIT (and optionally QUICKLOG_GIT_DATE, YYYY-MM-DD) instead.
    println!("cargo:rerun-if-env-changed=QUICKLOG_GIT_COMMIT");
    println!("cargo:rerun-if-env-changed=QUICKLOG_GIT_DATE");
    let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let (commit, commit_date) = if let Some(c) = env("QUICKLOG_GIT_COMMIT") {
        (c.chars().take(8).collect(), env("QUICKLOG_GIT_DATE").unwrap_or_default())
    } else {
        let commit = git(&["rev-parse", "--short=8", "HEAD"]).unwrap_or_else(|| "unknown".into());
        // Uncommitted changes in the app or its crates are marked with a "+".
        let dirty = git(&["status", "--porcelain", "--", "../app", "../crates"]).is_some();
        let commit = if dirty && commit != "unknown" { format!("{commit}+") } else { commit };
        (commit, git(&["log", "-1", "--format=%cs"]).unwrap_or_default())
    };
    let build_date = chrono_free_utc_date();
    println!("cargo:rustc-env=QUICKLOG_COMMIT={commit}");
    println!("cargo:rustc-env=QUICKLOG_COMMIT_DATE={commit_date}");
    println!("cargo:rustc-env=QUICKLOG_BUILD_DATE={build_date}");
    // Run again when HEAD moves (commit, checkout) or the index changes (staging, so the
    // "+" stays honest); otherwise the stamp is from the last time this script ran.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        for f in ["HEAD", "index", "logs/HEAD"] {
            println!("cargo:rerun-if-changed={dir}/{f}");
        }
    }
}

/// Today's UTC date as YYYY-MM-DD, without pulling a date crate into the build script.
fn chrono_free_utc_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}
