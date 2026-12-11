# QuickLog

QuickLog is a fast, single-window logbook for amateur radio, built around **TCI** control of
ExpertSDR radios. It is written in Rust with [egui](https://github.com/emilk/egui), runs on
**Windows, macOS and Linux**, and opens a 30,000-QSO log in under a second.

![QuickLog: QSO entry, CW keyer, CW decoder, logbook and worked before](docs/screenshots/dark.png)

## Why QuickLog

QuickLog started as a replacement for Log4OM 2, which over time had become sluggish and
cumbersome for day-to-day operating:

* **Slow to start and slow to respond.** Log4OM took 10 to 25 seconds to open a profile with
  about 31,000 QSOs, then spent another 26 seconds recalculating statistics. QuickLog is ready
  in about 0.75 seconds with the same log, and stays responsive while lookups, server sync and
  uploads run in the background.
* **Too many windows to work one station.** Rig control, the CW keyer, the cluster, lookups and
  the log each lived in their own window, often in their own helper program (CAT4OM, OmniRig,
  rigctld). QuickLog puts QSO entry, the CW keyer, the CW decoder, the worked-before grid and the
  logbook in **one window**. Only SSTV/WeFax gets a window of its own, because pictures need the room.
* **No helper programs for the radio.** QuickLog talks TCI directly to ExpertSDR2/3: frequency,
  mode, PTT, S-meter, CW keying, I/Q and audio all come over one WebSocket.

## Key features

* **Speed and simplicity.** One window, keyboard-first logging, panels you can hide, nothing
  that blocks the screen while it works.
* **TCI built in** (ExpertSDR2/3). Frequency, band and mode follow the radio; clicking a spot on
  the ExpertSDR panorama fills in the callsign; the radio reconnects on its own. A large red
  banner warns when the radio is not connected, so you never log a stale frequency.
* **CW keyer.** F1 to F12 macros sent through the radio over TCI, several macro sets, a Type CW
  window, Page Up/Down for speed, Esc to stop. Log4OM macros can be pasted in as they are.
* **CW decoder** from the radio's I/Q stream (receive only). Two decoders run side by side, a
  classic timing decoder and a small neural network, and their readings are combined letter by
  letter. A dictionary of QSO words and the Super Check Partial callsign list helps it read
  through noise and fades; uncertain letters are shown as guesses. Click a decoded callsign to
  put it in the entry field.
* **SSTV receive and send.** Martin, Scottie, Robot and PD modes, found automatically from the
  VIS header or started by hand for a weak or late signal. Slant, shift and noise smoothing can
  be adjusted after the picture is in. Send pictures from your own library with your callsign
  and a report drawn on them.
* **WeFax decoder.** Weather fax at 60, 90, 120 and 240 lines per minute, IOC 576 and 288,
  straightened from the chart's own margin bar so it stays square through clock drift and lost
  audio.
* **WSJT-X and JTDX.** QSOs they log are saved automatically over UDP, alongside GridTracker
  if you use it.
* **Worked before** at a glance: a band-by-mode grid for the entity, the callsign's previous
  QSOs, and a NEW ONE / New band / New mode badge as you type.
* **Lookups** from QRZ.com, then HamQTH, in the background and cached for 30 days.
* **Contest mode** with presets for 30 popular contests (CQ WW, WPX, ARRL DX, IARU, WAE, All Asian, NAQP, CWT and more), serial numbers, dupe checking, Super Check
  Partial, and Cabrillo export.
* **Uploads** to QRZ.com and LoTW (through TQSL), in the background, after each QSO, when idle,
  or on exit.
* **Your log stays on your computer**, in a local SQLite file. A MySQL/MariaDB server is
  optional: QuickLog can share a log with other computers, and with Log4OM itself, using
  Log4OM 2's own tables. It can also create an empty Log4OM-compatible database for you.
* **ADIF import and export**, and a read-only import from an existing Log4OM log.
* **Light, dark or system theme**, a size control on top of the system's scaling, and a choice
  of fonts.

| SSTV receive | SSTV send |
|---|---|
| ![SSTV receive](docs/screenshots/sstv-receive.png) | ![SSTV send](docs/screenshots/sstv-send.png) |

## What QuickLog does not do

QuickLog is deliberately small. It does not (yet) do:

* award tracking (DXCC, WAS, IOTA and so on, beyond the worked/confirmed grid per entity)
* QSL card management, printing labels, or eQSL
* a DX cluster or spot window (spots come from the ExpertSDR panorama)
* rig control by CAT, OmniRig or Hamlib: TCI is the only radio interface
* RTTY, PSK or other sound-card digital modes of its own (use WSJT-X or JTDX for FT8/FT4)
* satellite, rotator or antenna switching control
* statistics and reports

If you depend on these, keep your current logger for them: QuickLog can share the same MySQL
database with Log4OM, so both can run against one log.

## Documentation

The [user manual](docs/manual.md) explains each part of QuickLog by section: setup, logging,
the radio link, the CW keyer and decoder, SSTV and WeFax, digital modes, lookups, contests,
uploads, the shared database, and keyboard shortcuts.

## Installation

Download the build for your computer from the
[Releases](https://github.com/danweecc/quicklog/releases) page:

| System | Download |
|---|---|
| Windows 10/11 (64-bit) | `QuickLog-<version>-windows-x64-setup.exe` (installer) or `-windows-x64.zip` |
| macOS (Apple silicon and Intel) | `QuickLog-<version>-macos-universal.dmg` |
| Ubuntu / Debian (64-bit) | `quicklog_<version>_amd64.deb` |
| Other Linux (64-bit) | `QuickLog-<version>-linux-x64.tar.gz` |

The builds are not code-signed, so Windows SmartScreen and macOS Gatekeeper ask once before
the first start. The [manual](docs/manual.md#installation) shows how to get past that, and
how to build QuickLog yourself.

### Building from source

You need a recent stable [Rust](https://rustup.rs) toolchain.

```
cargo test --workspace
cargo build --release -p quicklog
```

* **Windows**: Rust's GNU toolchain with a MinGW `gcc` on `PATH`, or MSVC. `env.sh` is an
  example for Git Bash; adjust it to your machine.
* **macOS**: `./scripts/macos-app.sh` builds QuickLog and makes `~/Applications/QuickLog.app`.
* **Linux**: install the GTK 3 and X11/Wayland development packages first (Ubuntu:
  `pkg-config libgtk-3-dev libxkbcommon-dev libwayland-dev libssl-dev`).

Installers are made by the scripts in [`packaging/`](packaging), and for every version tag by
the [release workflow](.github/workflows/release.yml).

### Where QuickLog keeps its data

| Windows | macOS | Linux |
|---|---|---|
| `%APPDATA%\QuickLog\` | `~/Library/Application Support/QuickLog/` | `~/.local/share/QuickLog/` |

It holds `log.sqlite` (the log), `settings.json`, `lookup_cache.json`, `refdata/` (country
files), `backups/`, and `sstv/` (received pictures and the send library).

Note that `settings.json` holds your service passwords and API keys in plain text. Keep it out of
anything you share.

## Project layout

| Folder | What it is |
|---|---|
| `app` | the egui application |
| `crates/logcore` | QSO model, SQLite store, ADIF, country resolver, worked-before index, band and grid helpers |
| `crates/radio` | TCI client: rig control, CW keyer, I/Q and audio streams |
| `crates/cwdecode` | CW decoder: classic decoder, neural network, dictionary and word reader |
| `crates/sstv` | SSTV encoder and decoder, WeFax decoder |
| `crates/wsjtx` | WSJT-X / JTDX UDP protocol |
| `crates/lookup` | QRZ.com and HamQTH lookups with a cache |
| `crates/l4o-import` | read-only import from Log4OM, and the Log4OM database schema |

## Status

QuickLog is a personal project in active use. It is used daily on Windows with ExpertSDR3 and
on macOS; the Linux build is newer and less tested. Expect rough edges, and please open an issue if something does not work for you.

## Acknowledgements

* Country data: AD1C's `cty_wt_mod.dat` from [country-files.com](https://www.country-files.com/).
* Super Check Partial: [supercheckpartial.com](http://www.supercheckpartial.com/).
* TCI protocol: Expert Electronics.
* Log4OM 2, whose database layout QuickLog uses so the two can share a log.

## License

MIT. See [LICENSE](LICENSE).
