# QuickLog user manual

QuickLog is a single-window logbook for amateur radio, built around TCI control of ExpertSDR
radios. This manual walks through each part of it in the order you are likely to meet them.

**Contents**

* [Installation](#installation)

1. [First start](#1-first-start)
2. [The main window](#2-the-main-window)
3. [Logging a QSO](#3-logging-a-qso)
4. [The radio link (TCI)](#4-the-radio-link-tci)
5. [CW keyer and macros](#5-cw-keyer-and-macros)
6. [CW decoder](#6-cw-decoder)
7. [SSTV: receiving pictures](#7-sstv-receiving-pictures)
8. [SSTV: sending pictures](#8-sstv-sending-pictures)
9. [WeFax: weather charts](#9-wefax-weather-charts)
10. [Worked before](#10-worked-before)
11. [The logbook](#11-the-logbook)
12. [WSJT-X and JTDX](#12-wsjt-x-and-jtdx)
13. [Callsign lookups](#13-callsign-lookups)
14. [Contest mode](#14-contest-mode)
15. [Uploads to QRZ.com and LoTW](#15-uploads-to-qrzcom-and-lotw)
16. [Importing and exporting](#16-importing-and-exporting)
17. [Your log: on this computer, and optionally on a server](#17-your-log-on-this-computer-and-optionally-on-a-server)
18. [Appearance](#18-appearance)
19. [Keyboard shortcuts](#19-keyboard-shortcuts)
20. [Files and folders](#20-files-and-folders)

![The main window: QSO entry, CW keyer, CW decoder, logbook and worked before](screenshots/dark.png)

---

## Installation

QuickLog runs on **Windows 10/11**, **macOS** (Apple silicon and Intel) and **Linux**
(built and tested on Ubuntu 22.04 and 24.04). Ready-made builds are on the project's
[Releases](https://github.com/danweecc/quicklog/releases) page.

### Windows

1. Download `QuickLog-<version>-windows-x64-setup.exe` and run it. It installs for your user
   only, so it needs no administrator rights, and adds QuickLog to the Start menu (and, if
   you tick it, the desktop).
2. The installer is not code-signed, so Windows SmartScreen may say it "protected your PC".
   Click **More info**, then **Run anyway**.

Prefer no installer? Download `QuickLog-<version>-windows-x64.zip`, unzip it anywhere and run
`QuickLog.exe`. To uninstall, use Settings › Apps (or delete the folder). Your log and settings
stay in `%APPDATA%\QuickLog\` either way.

### macOS

1. Download `QuickLog-<version>-macos-universal.dmg`, open it and drag **QuickLog** to
   **Applications**.
2. The app is not notarized by Apple, so the first time, **right-click** (or Control-click)
   QuickLog in Applications and choose **Open**, then **Open** again. After that it opens
   normally. If macOS says the app "is damaged", run this once in Terminal:

   ```
   xattr -dr com.apple.quarantine /Applications/QuickLog.app
   ```

### Linux (Ubuntu and Debian)

Download `quicklog_<version>_amd64.deb` and install it:

```
sudo apt install ./quicklog_<version>_amd64.deb
```

QuickLog then appears in your applications menu, or run `quicklog` from a terminal. For other
distributions, `QuickLog-<version>-linux-x64.tar.gz` holds the program on its own; it needs
GTK 3 and a working OpenGL or Vulkan driver.

On Linux the data folder is `~/.local/share/QuickLog/`.

### Building it yourself

You need a recent stable [Rust](https://rustup.rs) toolchain.

```
cargo build --release -p quicklog
```

The program is `target/release/quicklog` (`quicklog.exe` on Windows). On Windows the build uses
Rust's GNU toolchain with a MinGW `gcc` on `PATH`, or the MSVC toolchain. On Linux install the
GTK 3 and X11/Wayland development packages first (on Ubuntu: `pkg-config libgtk-3-dev
libxkbcommon-dev libwayland-dev libssl-dev`). On a Mac, `scripts/macos-app.sh` builds the app
and puts `QuickLog.app` in `~/Applications`.

The installers are made by the scripts in `packaging/`, and by the release workflow in
`.github/workflows/release.yml` for each version tag.

---

## 1. First start

QuickLog opens straight into the main window. Before your first QSO, open **Settings** (in the
menu bar) and fill in at least the **Station** page:

* **Callsign**, and **Operator** if someone else operates your station.
* **Grid locator**, used for distance and bearing to the other station.
* **Name**, **QTH**, **Radio**, **Antenna** and **Power**, which the CW macros and the
  contest exchange can use.

![Settings, Radio & CW page](screenshots/settings.png)

Press **Save** at the bottom of the Settings window. Settings has seven pages: Station, Radio &
CW, Lookups, Digital modes, Database, Uploads and Appearance. Each is described in the section
for the feature it controls.

### Coming from Log4OM

If Log4OM 2 is installed on the same computer, QuickLog reads its settings on first start
(read-only; Log4OM's files are never changed): your station details, CW macros, lookup
accounts, upload settings and database connection are copied in, with writing to the server
and uploads switched **off** until you turn them on. To bring in the log itself, either
point QuickLog at the same MySQL server (section 17), or use **Log › Import from Log4OM
(read-only)**, or export ADIF from Log4OM and use **Log › Import ADIF…**.

QuickLog also downloads the country file (AD1C's `cty_wt_mod.dat`) on first start and
refreshes it every two weeks. If Log4OM's copy is present, it is used until the download
arrives.

---

## 2. The main window

From top to bottom:

* **Menu bar**: Log, View, Settings and Help on the left. On the right, the radio's frequency,
  mode and S-meter (scroll over the frequency to tune), then the date and the time in UTC.
  Hover over the clock for your local time.
* **QSO entry**: callsign, reports, name, QTH, grid, comment, band, mode and frequency, with
  the Log QSO and Clear buttons. In contest mode a contest bar appears here too.
* **CW keyer**: the F-key macro buttons, the speed, and a box to type CW.
* **CW decoder**: the decoded text and a narrow spectrum around the VFO.
* **Logbook**: your QSOs, newest first, with a filter box.
* **Worked before** (right side): the band and mode grid for the entity and the callsign's
  previous QSOs.
* **Status bar** (bottom): the number of QSOs, DXCC entities worked and confirmed, the
  database state, uploads, the radio link, the WSJT-X/JTDX link, and how long QuickLog took
  to start.

![Main window, light theme](screenshots/light.png)

Every panel except QSO entry can be hidden in the **View** menu: CW keyer, CW decoder,
SSTV window, Logbook and Worked before. QuickLog remembers what you hide.

---

## 3. Logging a QSO

1. Type the callsign. As you type, QuickLog shows the country, CQ and ITU zones, DXCC number,
   and the distance and bearing from your grid. A badge tells you what this QSO would be:
   **NEW ONE** (a new DXCC entity), **New band**, **New mode**, **Not confirmed**,
   **New call** or **Worked**.
2. Name, QTH and grid fill in from a lookup in the background (section 13), or from an
   earlier QSO with the same station. Anything you type yourself is kept.
3. Reports default to 599 (or 59 on phone). The labels change with the mode: RST for CW,
   RS for phone, dB for digital modes.
4. Press **Ctrl+Enter** (or Shift+Enter; Cmd+Enter on a Mac) or click **Log QSO**.

Plain Enter never logs a QSO, so a stray key press can't log a half-typed contact. Tab and
Shift+Tab move between fields in a sensible order, skipping fields the radio already fills.

**Time.** The QSO start time is taken when you first type a callsign. Tick **Lock time** to
keep a fixed time, for example when logging a QSO from memory; unticked, the time is taken
when you save.

**Nickname.** The small field beside the name is the name you use on the air. `{OM}` in a CW
macro sends it, or "OM" when it is blank. It fills in from the looked-up first name unless you
type one.

**Band, mode and frequency** come from the radio while it is connected (shown as
"● live from radio"). If you change one by hand the entry switches to **manual**; click
**Follow radio** to take them from the radio again. When the radio is split, a **SPLIT** tag and
an **RX kHz** field appear; the receive frequency is logged as FREQ_RX.

**Clear** (or Shift+Esc) empties the entry. Plain Esc never clears it: Esc stops CW.

---

## 4. The radio link (TCI)

QuickLog talks to ExpertSDR2 and ExpertSDR3 over TCI, the WebSocket interface built into
those programs. No CAT program, virtual COM port, OmniRig or rigctld is needed.

**Setting it up.** In ExpertSDR, enable the TCI server (Options › TCI). In QuickLog, open
Settings › **Radio & CW**, tick **Connect to radio: TCI (ExpertSDR2/3)** and check the
**TCI address**. The default, `127.0.0.1:40001`, is ExpertSDR on the same computer. Save.

QuickLog connects on its own, retries in the background if ExpertSDR is not running yet, and
reconnects after the radio or the network drops. While connected you get:

* frequency, band and mode, which follow the radio (VFO A of the receiver in use)
* the S-meter in the menu bar, and tuning by scrolling over the frequency
* PTT and the CW keyer
* **spot clicks**: with "Clicking a spot on the ExpertSDR panorama fills in the callsign"
  ticked, clicking a cluster spot in ExpertSDR puts its call in the entry field
* I/Q for the CW decoder, and audio for SSTV and WeFax (both receive only)

![Radio not connected](screenshots/radio-down-light.png)

**When the radio is not connected**, a red **RADIO NOT CONNECTED** banner sits over the
frequency fields, the band, mode and frequency boxes turn red, and the menu bar shows
**RADIO OFFLINE**. You can still log, but check the band, mode and frequency by hand.
**Retry now** tries to connect at once.

---

## 5. CW keyer and macros

The CW keyer sends Morse through the radio over TCI, so the radio does the keying and timing.

* **F1 to F12** send the macros on the keyer bar (the first ten have buttons; F11 and F12
  work from the keyboard). Hover over a button to see what it will send for this QSO.
* **Page Up / Page Down** change the speed by 2 wpm; the − and + buttons by 1.
* **Esc** stops sending at once.
* **Type CW**: type in the box on the keyer bar and press Enter to send it. **Alt+K** (or **Type CW…**) opens
  a larger Type CW window: Enter sends, Esc stops (and closes it when nothing is sending).
  F-keys and macro variables such as `{CALL}` work there too.

**Macros** are edited in Settings › Radio & CW › **CW macros** (or with **Edit macros…** on the
keyer bar). Each macro has a label (shown on the button) and the text sent. Variables are
filled from the entry fields and your station details:

| Variable | Log4OM token | Sends |
|---|---|---|
| `{CALL}` | `!` | their callsign |
| `{MYCALL}` | `*` | your callsign (`{OPERATOR}` for the operator) |
| `{RST}` | `<STTXF>` | report sent, long form (599) |
| `{RSTC}` | `<STTX>` | report sent with cut numbers (5NN) |
| `{RSTR}` `{RSTRC}` | | report received, long / short |
| `{NAME}` `{QTH}` `{GRID}` `{COUNTRY}` | `<NAME>` | their details |
| `{OM}` | | their nickname, or OM when blank |
| `{MYNAME}` `{MYQTH}` `{MYGRID}` `{MYRIG}` `{MYANT}` | `<MY_NAME>` `<MY_QTH>` | your details |
| `{STX}` `{STXC}` | `<CONT_TX>` | contest: serial sent (007 / TT7) |
| `{EXCH}` | | contest: exchange sent |
| `{SRX}` `{SRXS}` | `<CONT_RX>` | contest: serial / exchange received |

Log4OM's tokens work as they are, so you can paste macros from Log4OM. **Reload from Log4OM**
replaces the current set with Log4OM's current macro file.

**Macro sets.** Keep several sets (for example one for ragchews and one for contests) and
switch between them with the **Macro set** box on the keyer bar. In Settings you can add,
rename, duplicate and delete sets. Only the first ten macros of a set get F-key buttons, so
move the ones you use most to the top.

---

## 6. CW decoder

The CW decoder reads Morse from the radio's **I/Q stream** over TCI. It only listens: nothing
on the radio is changed. Turn it on with **View › CW decoder**.

**The panel** shows:

* the receiver it decodes (RX1, RX2 or RX3; click to change) at that receiver's VFO A
* the signal-to-noise ratio in the decoder's filter, and the frequency of the signal it copies
* a spectrum strip of ±1.5 kHz around the VFO. The VFO is the thin line; the signal being
  copied is the coloured line
* the last two lines of decoded text. Older text is dimmed

**Choosing the signal.** With **Follow VFO** on, the decoder copies the strongest signal near
the VFO, so tuning the radio is all you need. Click a signal in the spectrum strip to hold that
one instead; double-click (or click Follow VFO again) to follow the VFO. **Clear** empties the
text.

**Callsigns in the text** are underlined: click one to put it in the Callsign field. A word the
decoder corrected shows what was actually heard when you hover over it.

**How it reads.** Two decoders run side by side: a classic decoder that follows keying and
timing and shows each letter as soon as it ends, and a small neural network that reads whole
words a couple of seconds behind the signal. Both read through a dictionary of QSO words
(CQ, DE, TU, 5NN, names, Q-codes...) and the Super Check Partial callsign list, and they learn
the callsigns repeated in the QSO you are copying.

Settings › **Appearance › CW decoder** controls how the text is read and shown:

* **Reading**: **Combined** (the default) merges both decoders letter by letter: where they
  differ it takes the neural network's letter if the network was sure of it, else the classic
  decoder's, shown as a guess. This makes the fewest errors. **Classic** and **Neural** show
  one decoder alone.
* **Neural guesses below**: letters the network was less sure of than this threshold are shown
  in amber as guesses.
* **Guess lost dits/dahs**: in a fade a dit or dah can be lost (Q heard as M T). The decoder
  restores it only where that makes a known word, call or Q-code, and shows it in amber.
* **Correct garbled words**: a garbled word is corrected from where it stands in the over
  (GQ KQ DE at the start of an over becomes CQ CQ DE; a call sent twice is made the same). Names
  and places are left alone. Corrected words are amber.
* **Hand-sent spacing**: for slow, hand-sent code, a pause inside a known word or call may be
  the sender's, not a word gap. Leave it off for machine-sent code.
* **My transmitted text**: the decoder also hears what you send. Choose whether to show it in
  colour.

**I/Q span.** ExpertSDR only sends I/Q for the panorama centre plus or minus half the I/Q
sample rate. If the VFO is outside that span the panel says so; click **Centre panorama** (it
only moves the panorama, not the VFO), or raise the I/Q sample rate in ExpertSDR.

**Saving CPU.** With "Pause the CW decoder while a picture comes in" (Settings › Radio & CW),
the decoder rests while an SSTV picture or WeFax chart is being received.

---

## 7. SSTV: receiving pictures

Open the SSTV window with **View › SSTV window**. It is a separate window, so you can put it on
another screen; QuickLog remembers its size and place. It decodes the radio's **audio** over
TCI and changes nothing on the radio.

**The top bar** has, from the left:

* the **RX / TX** switch: green RX is the receive page, red TX the send page (section 8).
  Switching pages never transmits
* the **mode**: **Auto (VIS)** reads the mode from each picture's VIS header. You can also
  pick a fixed SSTV mode, or a WeFax line rate (section 9)
* the **receiver** (RX1, RX2, RX3) whose audio is decoded
* the status: listening, the mode found, lines received, the measured mistuning and the
  sender's clock error, and how many lines had their sync pulse
* an audio level meter
* **● Start**: start receiving now without waiting for a header, for a weak signal or one you
  tuned in late. It uses the mode chosen on the left, or works the mode out after a few lines
* **⋯** (more): open the pictures folder, decode the last few minutes again, or decode a WAV
  recording

![The SSTV window, receive page](screenshots/sstv-receive.png)

**Modes:** Martin 1 and 2, Scottie 1 and 2, Robot 36 and 72, PD 50, 90, 120, 160, 180, 240
and 290.

**While a picture comes in** it is drawn line by line. QuickLog corrects the slant from the
sender's clock and the mistuning from the VIS header as it goes, then fits the whole picture
again when it ends. Pictures whose header was missed are still picked up from the sync pulses.

**Received pictures** appear in the gallery along the bottom and are saved as PNG files in the
`sstv` folder of the data folder (section 20). Click a thumbnail to look at it; **Back to live**
returns to the picture coming in. For a saved picture you can:

* **Slant**: straighten it by hand, on top of the automatic correction
* **Shift**: move it left or right
* **Smoothing**: noise smoothing for weak pictures. Colour is smoothed much more than
  brightness, so a noisy picture loses its confetti colours. **Auto** uses as much as the noise
  measured in the picture calls for; 0 shows it as received
* **Show file** in Explorer or Finder, or **Delete for good**

Slant, shift and smoothing need the picture's recording, which is kept for the newest few
pictures. To keep every picture as received, turn off "Smooth noise in SSTV pictures" in
Settings › Radio & CW; the Smoothing slider still works afterwards.

---

## 8. SSTV: sending pictures

Click the green **RX** button in the SSTV window to switch to the red **TX** page.

1. **Add pictures…** copies pictures (PNG, JPEG, BMP, GIF or WebP) into your picture library.
   **Folder** opens the library folder, where you can also put files directly.
2. Pick a picture from the library at the bottom. The preview shows it cropped to the mode.
3. Choose the **mode** to send in. The length of the transmission is shown beside it.
4. Optionally tick **Callsign** to put your callsign large at the top, and type text for the
   bottom, one line per line on the picture. Macros work here: `{CALL} UR {RS}` and so on
   (`{RS}` is 595 unless a report is filled in).
![The SSTV window, send page](screenshots/sstv-send.png)

5. Press **Transmit**. QuickLog keys the radio and sends the picture as audio over TCI.
   **Esc** or **Stop** ends the transmission.

---

## 9. WeFax: weather charts

WeFax (HF weather fax) is received in the SSTV window.

* In **Auto (VIS)**, QuickLog recognises a WeFax start tone and its line rate by itself, and
  tells a chart from an SSTV picture by its line rate and the absence of SSTV sync pulses.
* Or choose **WeFax 60, 90, 120 or 240 LPM** in the mode box (120 is the usual). The width (IOC
  576 or 288) comes from the start tone.
* Tune the radio in USB so the signal sits at the usual audio frequencies (dial about 1.9 kHz
  below the published carrier frequency).

If you tuned in after the start tone, press **● Start**: the lines are placed from the phasing
signal if one comes, otherwise set the **Shift** by hand afterwards.

Charts are kept in grey scale and are not smoothed (fine lines and text are what they carry).
QuickLog lines every row up on the chart's black margin bar, so the chart stays square through
the sender's clock drift, small audio clock slips and short dropouts. Slant and Shift work on
charts as they do on SSTV pictures.

---

## 10. Worked before

The panel on the right updates as you type a callsign:

* **The entity** and how many QSOs you have with it, with a grid of bands (160 m to 6 m) by
  mode group (CW, phone, digital). A green dot is confirmed, an amber dot worked but not
  confirmed.
* **The callsign's previous QSOs**: date, band, mode and reports. "First contact" when there
  are none.

Confirmation counts LoTW and paper QSL. The worked-before index is built in memory when
QuickLog starts (in a few milliseconds) and kept up to date as you log.

---

## 11. The logbook

The logbook lists your QSOs newest first. Columns fit their contents; contest columns appear
when the log has contest QSOs.

* **Filter**: type part of a call, country, band, mode, name or contest. The count shows how
  many QSOs match.
* **Edit**: double-click a QSO, or right-click › Edit…, to open the edit window. There you can
  change the time, band, frequency, mode, reports, name, QTH, grid, comment and contest
  fields, and see its confirmations. Ctrl+Enter saves.
* **Delete**: select a QSO and press **Delete** (or the Delete button, or right-click ›
  Delete…). QuickLog always asks first.

With a shared server, edits and deletions are sent to the server too (section 17).

---

## 12. WSJT-X and JTDX

QuickLog logs the QSOs that WSJT-X or JTDX report. It does not show their decodes; WSJT-X,
JTDX or GridTracker already do that.

In Settings › **Digital modes**:

* tick **WSJT-X / JTDX link** and set the **UDP port** (default 2237)
* tick **Log QSOs that WSJT-X/JTDX report**
* optionally set a **multicast group** (for example 239.0.0.1) and port, so GridTracker and
  QuickLog can listen to the same programs

In WSJT-X (Settings › Reporting) or JTDX, set the UDP server to the same address and port, and
turn on "Accept UDP requests" if offered. QuickLog accepts both the binary protocol and plain
ADIF (such as JTDX's second UDP server).

The status bar shows the link: "Listening on UDP 2237", then the program, mode and frequency
once one connects. A QSO it logs appears in the log within a second.

---

## 13. Callsign lookups

In Settings › **Lookups**, enter your **QRZ.com** and/or **HamQTH** username and password. While
you type a callsign, QuickLog looks it up in the background: QRZ.com first, then HamQTH. Name,
QTH and grid fill in when the answer arrives, without overwriting anything you typed.

Answers are cached for 30 days in `lookup_cache.json`, so the same call is not looked up twice.
Names also come from your earlier QSOs with the station, which works offline. A QRZ.com XML
subscription gives the most complete answers.

---

## 14. Contest mode

Turn it on with **View › Contest mode**. A **CONTEST** bar appears in the QSO entry:

* **Contest**: choose one of the presets, or **Other contests (ADIF list)** for any contest
  ADIF knows. Presets include CQ WW (CW, SSB, RTTY), CQ WPX, CQ 160, WW Digi, ARRL DX, ARRL 10 m,
  ARRL RTTY Roundup, IARU HF, Japan International DX, JARL All Asian, Oceania DX, Asia-Pacific
  Sprint, WAE, SAC, Russian DX, Hungarian DX, NAQP and the CWops CWT. Each fills in the exchange
  you send (your CQ zone, ITU zone, power, grid or name) and the fields you receive.
* **Sent #**: tick to send a running serial number, which goes up after each QSO.
  Macro: `{STX}`.
* **Sent exch**: the exchange you send. Macro: `{EXCH}`.
* **Rcvd # / Rcvd exch**: what the other station sends.
* **Super check**: suggests known contest calls from the Super Check Partial list (MASTER.SCP)
  while you type, flags calls that are not in it, and flags near misses (one character
  different).

![Contest mode](screenshots/contest.png)

The badge beside the callsign becomes **DUPE** when the station is already in this contest on
this band and mode.

**Pausing and ending.** Turning contest mode off (View › Contest mode) pauses the contest: QSOs are then logged
normally, and **Resume contest** picks up where you left off, with the next serial number.
**End contest** (on the paused bar) finishes it. Its QSOs stay in the log either way.

**Submitting.** **Log › Export contest log for submission** writes a Cabrillo file for the
contest robot, with your station details, category and the QSOs of this contest.

---

## 15. Uploads to QRZ.com and LoTW

In Settings › **Uploads**:

* **QRZ.com logbook**: tick "Send QSOs to my QRZ.com logbook" and paste your **Logbook API key**
  (from your QRZ.com logbook settings). **Test QRZ key** checks it without uploading anything.
* **LoTW (via TQSL)**: tick "Sign and send QSOs to LoTW", point to the **TQSL program**, and
  enter the **Station location** name as it is in TQSL and the **Certificate password** if your
  key has one. **Test TQSL** signs a dummy QSO to a local file; nothing is uploaded.

Then choose **when** to send:

* **Right after each QSO** (20 seconds later, so a quick correction goes too)
* **When there's been no activity for** a number of minutes
* **When QuickLog is closed**

**Only QSOs from (YYYY-MM-DD)** keeps older QSOs out, for example ones already uploaded from
another logger. Each QSO is marked as sent once accepted, and ones a service already has count
as sent. QRZ.com is sent at about one QSO a second; LoTW in batches at most every 5 minutes.
The status bar shows progress and problems, such as an expired LoTW certificate.

**Use Log4OM's details** copies the upload settings from Log4OM, with uploads off.

---

## 16. Importing and exporting

All in the **Log** menu:

* **Import ADIF…**: adds the QSOs of an ADIF file. QSOs already in the log are skipped, and
  the country is filled in where the file has none.
* **Export ADIF…**: writes the whole log as an ADIF file.
* **Export contest log for submission**: a Cabrillo file for the current contest (section 14).
* **Import from Log4OM (read-only)**: reads the whole log from the MySQL database in Log4OM's
  settings. Log4OM's database is only read, never changed.

There is also a command-line importer, `l4o-import`, which writes a Log4OM log into a new
SQLite file and refuses to overwrite an existing one:

```
cargo run --release -p l4o-import -- --out <new.sqlite> --cty <path to cty_wt_mod.dat>
```

---

## 17. Your log: on this computer, and optionally on a server

QuickLog keeps the whole log in a database file on this computer
(`log.sqlite` in `%APPDATA%\QuickLog\` on Windows, `~/Library/Application Support/QuickLog/` on a Mac).
It always opens from that file, so it is ready in about a second whether or not a server is reachable.

A MySQL or MariaDB server is **optional**. It is how several computers (or QuickLog and Log4OM)
share one log.

### Without a server

This is how QuickLog starts on a new computer that has no Log4OM settings to copy.
Settings › **Database** › "Sync with a MySQL / MariaDB server" is off, and the status bar says
**Log on this PC only**. Everything works: logging, editing, deleting, lookups, ADIF import
and export, uploads to QRZ.com and LoTW. Nothing is lost if you never add a server.

### With a server

Turn on "Sync with a MySQL / MariaDB server" and fill in the server, port, database name,
user and password, then press **Test connection**.

* QuickLog still works from the copy on this computer. In the background it checks the server
  every minute (Settings: "Check for changes every") and fetches only QSOs that are new or
  changed, and removes ones another client deleted.
* **Writing** is a separate switch: "Save new, edited and deleted QSOs to the server". While it
  is off, the server is only read. QSOs you log, edit or delete wait on this computer; the status
  bar shows how many are waiting. When you turn writing on, they are all sent.
* If the server can't be reached (no internet, server down), QuickLog carries on with the copy
  here and tries again every 30 seconds. Nothing you log in the meantime is lost; it is sent once
  the server is back.
* **Duplicates**: before sending a QSO, QuickLog checks whether another client already logged the
  same call on the same band and kind of mode (CW, phone or digital) within 3 minutes (Settings:
  "Duplicates"). If so, it links to that copy instead of writing a second one.

The database uses Log4OM 2's own tables, so Log4OM and QuickLog can use the same server at
the same time.

### Setting up a new, empty server

You don't need Log4OM to create the database.

1. Install MySQL 8 or MariaDB 10.5+ (or use a hosted one) and create a user for QuickLog.
   That user needs the right to create a database, or you create an empty database for it
   yourself (for example `CREATE DATABASE log4om2;`) and give it all rights on that database.
2. In QuickLog, open Settings › Database, turn on "Sync with a MySQL / MariaDB server" and
   enter the server, port, user, password and the database name you want (default `log4om2`).
   Leave **Writing** off for now.
3. Press **Create empty database**. QuickLog creates the database (if it doesn't exist) with
   Log4OM 2's tables, column for column, plus an index on the callsign so duplicate checks stay
   fast. If the database already has a log, it says how many QSOs it has and **changes nothing**.
4. Press **Test connection**: it should say "Connected: 0 QSOs on the server".
5. Press Save. Your QSOs stay on this computer and are listed as waiting.
6. Turn **Writing** on and press Save. QuickLog sends your whole log to the new server in the
   background, with progress in the status bar. About 31,000 QSOs took a minute on a local
   server; over the internet expect longer. You can keep logging meanwhile.

Other computers then point at the same server, database, user and password. A QuickLog on
another computer downloads the log on its first sync. Log4OM can use it too: in Log4OM choose
MySQL (or MariaDB) as the database and enter the same details.

### Switching to another server

QuickLog remembers which server its QSOs came from. If you point it at a different server or
database (including a new, empty one), it does **not** delete QSOs here that the new server
doesn't have. Instead every QSO here becomes "logged here" again:

* QSOs the new server already has (same call, band, mode and time) are matched with its copy.
* The rest wait to be sent, and are sent when Writing is on.

So you can move your log to a new server just by changing the settings and turning Writing on.

### Things to know

* Only one switch decides whether anything is written: Writing. With it off, QuickLog never
  changes the server.
* "Create empty database" never deletes or alters an existing database or table.
* A copy of `log.sqlite` is kept in the `backups` folder next to it.

---

## 18. Appearance

* **Theme** (View menu, or Settings › Appearance): System, Light or Dark.
* **Size** (View menu): − and + change everything by 10%, on top of your display's own scaling,
  so QuickLog looks right on 4K, HD and laptop screens.
* **Font** (Settings › Appearance): Standard, the system font (San Francisco on a Mac, Segoe UI
  on Windows), or a narrower font to fit more on the screen. A font that is not installed is
  marked. **Font size** adds to every text size (0 is the original).
* Settings › Appearance also holds the options for the CW keyer, Worked before and the CW
  decoder (section 6).

---

## 19. Keyboard shortcuts

| Key | Does |
|---|---|
| Ctrl+Enter, Shift+Enter (Cmd+Enter on a Mac) | log the QSO |
| Tab, Shift+Tab | next / previous field |
| F1 to F12 | send CW macro 1 to 12 |
| Esc | stop sending CW (closes the Type CW window when nothing is sending) |
| Shift+Esc | clear the QSO entry |
| Page Up / Page Down | CW speed up / down by 2 wpm |
| Alt+K | open the Type CW window |
| Delete | delete the selected QSO in the logbook (asks first) |
| Esc (SSTV send page) | stop transmitting a picture |

---

## 20. Files and folders

Everything QuickLog keeps is in one data folder:

* Windows: `%APPDATA%\QuickLog\`
* macOS: `~/Library/Application Support/QuickLog/`
* Linux: `~/.local/share/QuickLog/`

| File or folder | What it is |
|---|---|
| `log.sqlite` | your log |
| `backups/` | copies of `log.sqlite` |
| `settings.json` | all settings, **including service passwords and API keys in plain text** |
| `lookup_cache.json` | QRZ.com / HamQTH answers, kept for 30 days |
| `refdata/` | the country file (`cty_wt_mod.dat`) and the Super Check Partial list |
| `sstv/` | received SSTV pictures and WeFax charts (PNG), with recent recordings |
| `sstv/library/` | pictures to send |

To move QuickLog to another computer, copy the whole folder while QuickLog is closed. Don't
share `settings.json`: it holds your passwords.

Only one copy of QuickLog runs at a time; starting a second one brings up the first.
