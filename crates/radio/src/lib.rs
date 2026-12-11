//! Radio control. TCI (Expert Electronics ExpertSDR2/3) is built in, covering rig state,
//! control and the CW keyer over one WebSocket, so no helper programs are needed.

pub mod tci;

/// Live radio state as last reported by the radio.
#[derive(Clone, Debug, Default)]
pub struct RadioState {
    pub connected: bool,
    /// Human-readable status ("Connected to SunSDR2DX", "Waiting for ExpertSDR3...").
    pub status: String,
    pub device: String,
    /// VFO A / B frequency of receiver 0, Hz.
    pub vfo_a_hz: u64,
    pub vfo_b_hz: u64,
    /// Centre of receiver 0's panorama (the I/Q stream is centred here), Hz.
    pub dds_hz: u64,
    /// Mode of receiver 0, upper-case (CW, USB, LSB, DIGU, ...).
    pub mode: String,
    pub split: bool,
    /// Transmit frequency as reported by the radio (TCI TX_FREQUENCY), Hz.
    pub tx_hz: u64,
    pub ptt: bool,
    pub tune: bool,
    pub cw_speed_wpm: u32,
    /// S-meter of receiver 0 in dBm.
    pub smeter_dbm: Option<f32>,
    pub tx_power_w: Option<f32>,
    pub swr: Option<f32>,
    /// A CW macro is being sent (from hand-off until the radio drops back to receive).
    pub cw_sending: bool,
    /// When the last macro was handed to the radio (to time out if TX never starts).
    pub cw_sent_at: Option<std::time::Instant>,
    /// About when the last macro will have been sent, from its length and the speed.
    pub cw_until: Option<std::time::Instant>,
    /// Last spot clicked on the ExpertSDR panorama: (callsign, Hz). `spot_click_seq`
    /// increases with every click so repeated clicks on the same spot are noticed.
    pub spot_click: Option<(String, u64)>,
    pub spot_click_seq: u64,
    /// Receivers the radio has (TCI TRX_COUNT; 0 until it says).
    pub trx_count: u32,
    /// Each receiver's state as reported (index = TCI trx: 0 is RX1), read-only.
    pub rx: Vec<RxInfo>,
}

/// One receiver's state as last reported by the radio.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RxInfo {
    /// VFO A, Hz.
    pub vfo_a_hz: u64,
    /// Panorama centre (its I/Q stream is centred here), Hz.
    pub dds_hz: u64,
    /// Mode, upper-case.
    pub mode: String,
    /// Switched on (TCI RX_ENABLE); None until the radio says. RX1 is always on.
    pub enabled: Option<bool>,
}

/// Most receivers tracked.
pub const MAX_RX: u32 = 8;

impl RadioState {
    /// Receiver `n`'s state (index = TCI trx), if the radio has reported it.
    pub fn receiver(&self, n: u32) -> Option<&RxInfo> {
        self.rx.get(n as usize)
    }

    /// Receivers to offer: as many as the radio has (at least one).
    pub fn receivers(&self) -> u32 {
        self.trx_count.clamp(1, MAX_RX)
    }

    /// Receiver `n` is known to be switched off (RX1 never is).
    pub fn rx_off(&self, n: u32) -> bool {
        n != 0 && self.receiver(n).is_some_and(|r| r.enabled == Some(false))
    }

    /// Receiver `n`'s state to change, if `n` is in range.
    pub fn rx_mut(&mut self, n: u32) -> Option<&mut RxInfo> {
        if n >= MAX_RX {
            return None;
        }
        if self.rx.len() <= n as usize {
            self.rx.resize(n as usize + 1, RxInfo::default());
        }
        self.rx.get_mut(n as usize)
    }

    /// True while a macro is (or is about to be) transmitting. Clears itself if the radio
    /// never keyed within 3 s of the hand-off.
    pub fn cw_busy(&self) -> bool {
        self.cw_sending && (self.ptt || self.cw_sent_at.map(|t| t.elapsed().as_secs_f32() < 3.0).unwrap_or(false))
    }

    /// We are (or may be) on the air: the radio says it is transmitting or tuning, or our
    /// keyer is sending a macro. With break-in the radio's TX report can lag the keying or
    /// not come at all, so a macro counts until it should have finished.
    pub fn transmitting(&self) -> bool {
        let now = std::time::Instant::now();
        self.ptt || self.tune || self.cw_busy() || self.cw_sending && self.cw_until.is_some_and(|t| now < t)
    }

    /// Receive frequency (VFO A), kHz.
    pub fn freq_khz(&self) -> Option<f64> {
        (self.vfo_a_hz > 0).then(|| self.vfo_a_hz as f64 / 1000.0)
    }

    /// Transmit frequency, kHz: the radio's reported TX frequency, else VFO B when
    /// split, else VFO A.
    pub fn tx_khz(&self) -> Option<f64> {
        // Only trust a separate TX frequency when the radio says split is on.
        // TX_FREQUENCY can be stale until the radio transmits, so VFO B comes first.
        let hz = if self.split && self.vfo_b_hz > 0 {
            self.vfo_b_hz
        } else if self.split && self.tx_hz > 0 {
            self.tx_hz
        } else {
            self.vfo_a_hz
        };
        (hz > 0).then(|| hz as f64 / 1000.0)
    }

    /// Working split: transmitting away from where we listen.
    pub fn is_split(&self) -> bool {
        self.split && matches!((self.tx_khz(), self.freq_khz()), (Some(t), Some(r)) if (t - r).abs() > 0.0005)
    }

    /// Logging mode derived from the radio mode.
    pub fn log_mode(&self) -> &str {
        match self.mode.as_str() {
            "CW" | "CWL" | "CWU" => "CW",
            "USB" => "USB",
            "LSB" => "LSB",
            "AM" | "SAM" => "AM",
            "FM" | "NFM" | "WFM" => "FM",
            "FT8" | "DIGU" | "DIGL" => "FT8",
            "FT4" => "FT4",
            "RTTY" => "RTTY",
            "BPSK" => "PSK31",
            "JT65" => "JT65",
            "JT9" => "JT9",
            "WSPR" => "WSPR",
            "" => "",
            _ => "USB",
        }
    }
}
