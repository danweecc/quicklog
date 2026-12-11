#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod contests;
mod cwrx;
mod scp;
mod sstv;
mod sstv_tx;
mod settings;
mod sync;
mod uploads;
mod theme;
mod ui;
mod version;

fn main() -> eframe::Result {
    let started = std::time::Instant::now();
    JournalingLogger::install();
    // One copy at a time: two copies writing the same log is how logs get damaged.
    let (_instance, instance_note) = match claim_single_instance() {
        Instance::Mine(f) => (Some(f), None),
        Instance::Unchecked(why) => (None, Some(why)),
        Instance::Taken => {
            rfd::MessageDialog::new()
                .set_title("QuickLog")
                .set_description(if cfg!(target_os = "macos") {
                    "QuickLog is already running. Look for its window in the Dock."
                } else {
                    "QuickLog is already running. Look for its window on the taskbar."
                })
                .show();
            return Ok(());
        }
    };
    // A panic in a windowed app vanishes without a trace: note it in the journal first.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        app::journal(&format!("crash: {info}"));
        default_hook(info);
    }));
    app::journal(&format!("start {} {}", version::summary(), std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()));
    if let Some(why) = instance_note {
        app::journal(&format!("could not check for another running copy ({why}); started anyway"));
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(version::title())
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([760.0, 500.0])
            .with_icon(window_icon()),
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    let result = eframe::run_native("QuickLog", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, started)))));
    if let Err(e) = &result {
        app::journal(&format!("stopped with error: {e}"));
    }
    result
}

enum Instance {
    /// This copy holds the lock; keep the file open until the app closes.
    Mine(std::fs::File),
    /// Another QuickLog holds the lock.
    Taken,
    /// The lock could not be tried at all: start anyway rather than refuse wrongly.
    Unchecked(String),
}

/// Claims the data folder with an OS lock on a file in it. Only another running QuickLog can hold
/// that lock, and the OS lets it go when that copy closes or crashes, so a stale file never blocks
/// a start. (A fixed local port used to serve this purpose, but Windows can reserve port ranges
/// for Hyper-V/WinNAT, and then the bind failed with no other QuickLog running.)
fn claim_single_instance() -> Instance {
    let dir = settings::data_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Instance::Unchecked(format!("{}: {e}", dir.display()));
    }
    let path = dir.join("quicklog.lock");
    let file = match std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path) {
        Ok(f) => f,
        Err(e) => return Instance::Unchecked(format!("{}: {e}", path.display())),
    };
    match file.try_lock() {
        Ok(()) => Instance::Mine(file),
        Err(std::fs::TryLockError::WouldBlock) => Instance::Taken,
        Err(std::fs::TryLockError::Error(e)) => Instance::Unchecked(format!("{}: {e}", path.display())),
    }
}

/// Logs to stderr as env_logger does, and also puts errors (and warnings from the window and GPU
/// libraries) in the journal: eframe stops the app on a GPU or window error after only logging it,
/// and stderr is invisible in a Windows app, so without this a sudden close leaves no trace.
struct JournalingLogger {
    inner: env_logger::Logger,
    journaled: std::sync::atomic::AtomicU32,
}

impl JournalingLogger {
    /// Most log records journaled in one run (a library stuck in an error loop must not fill the disk).
    const MAX_JOURNALED: u32 = 50;

    fn install() {
        let inner = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).build();
        // Warnings always reach us, whatever RUST_LOG says, so the journal gets them.
        let max = inner.filter().max(log::LevelFilter::Warn);
        if log::set_boxed_logger(Box::new(JournalingLogger { inner, journaled: std::sync::atomic::AtomicU32::new(0) })).is_ok() {
            log::set_max_level(max);
        }
    }

    fn worth_journaling(record: &log::Record) -> bool {
        match record.level() {
            log::Level::Error => true,
            log::Level::Warn => {
                let t = record.target();
                ["eframe", "egui_wgpu", "egui_winit", "wgpu", "winit"].iter().any(|p| t.starts_with(p))
            }
            _ => false,
        }
    }
}

impl log::Log for JournalingLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn || self.inner.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        if self.inner.matches(record) {
            self.inner.log(record);
        }
        if Self::worth_journaling(record)
            && self.journaled.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < Self::MAX_JOURNALED
        {
            app::journal(&format!("{} {}: {}", record.level(), record.target(), record.args()));
        }
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

/// Title-bar / taskbar / Dock icon, decoded from the PNG baked into the binary.
fn window_icon() -> egui::IconData {
    let decode = || -> Option<egui::IconData> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(&include_bytes!("../assets/quicklog-256.png")[..]));
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        (info.color_type == png::ColorType::Rgba).then(|| egui::IconData {
            rgba: buf[..info.buffer_size()].to_vec(),
            width: info.width,
            height: info.height,
        })
    };
    decode().unwrap_or_default()
}

/// Ask the GPU for the biggest window surface it can do. egui-wgpu asks for 8192 pixels only, and
/// wgpu treats a bigger window as a fatal error: on a 4K screen a window stretched or carried across
/// monitors past 8192 pixels crashed QuickLog. Most GPUs do 16384 or 32768.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{wgpu, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.device_descriptor = std::sync::Arc::new(|adapter: &wgpu::Adapter| {
        let base = if adapter.get_info().backend == wgpu::Backend::Gl {
            wgpu::Limits::downlevel_webgl2_defaults()
        } else {
            wgpu::Limits::default()
        };
        let side = adapter.limits().max_texture_dimension_2d.max(8192);
        wgpu::DeviceDescriptor {
            label: Some("egui wgpu device"),
            required_limits: wgpu::Limits { max_texture_dimension_2d: side, ..base },
            ..Default::default()
        }
    });
    WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
}
