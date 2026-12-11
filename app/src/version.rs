//! Version and build stamp, shown in the title bar and the About window.

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Short git commit hash; a trailing "+" means the build had uncommitted changes.
pub const COMMIT: &str = env!("QUICKLOG_COMMIT");
pub const COMMIT_DATE: &str = env!("QUICKLOG_COMMIT_DATE");
pub const BUILD_DATE: &str = env!("QUICKLOG_BUILD_DATE");

/// The window title: "QuickLog 0.1.0".
pub fn title() -> String {
    format!("QuickLog {VERSION}")
}

/// "Windows x86_64", "macOS aarch64", ...
pub fn platform() -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    format!("{os} {}", std::env::consts::ARCH)
}

/// One line for the journal and for pasting into a bug report.
pub fn summary() -> String {
    format!("QuickLog {VERSION} ({COMMIT}, built {BUILD_DATE}, {})", platform())
}
