//! WSJT-X / JTDX UDP protocol (NetworkMessage.hpp): decodes, status and logged QSOs in,
//! "Reply" (call a station) out. Works directly with WSJT-X/JTDX or behind GridTracker.

use chrono::{Duration as CDuration, NaiveDate, NaiveDateTime, NaiveTime};
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const MAGIC: u32 = 0xadbc_cbda;

#[derive(Clone, Debug, PartialEq)]
pub struct Decode {
    pub id: String,
    pub is_new: bool,
    /// Milliseconds since midnight UTC.
    pub time_ms: u32,
    pub snr: i32,
    pub dt: f64,
    pub df: u32,
    pub mode: String,
    pub message: String,
    pub low_confidence: bool,
}

impl Decode {
    /// The calling station in "CQ DX K1ABC FN42", "K1ABC 9V1ZV -10" etc.
    pub fn caller(&self) -> Option<String> {
        let w: Vec<&str> = self.message.split_whitespace().collect();
        let is_call = |s: &str| {
            let s = s.trim_matches(|c| c == '<' || c == '>');
            s.len() >= 3 && s.chars().any(|c| c.is_ascii_digit()) && s.chars().any(|c| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '/')
        };
        let clean = |s: &str| s.trim_matches(|c| c == '<' || c == '>').to_string();
        if w.first() == Some(&"CQ") {
            // CQ [modifier] CALL [GRID]
            return w.iter().skip(1).find(|s| is_call(s)).map(|s| clean(s));
        }
        // "TO FROM ..." → sender is the second word
        w.get(1).filter(|s| is_call(s)).map(|s| clean(s))
    }

    pub fn grid(&self) -> Option<String> {
        let last = self.message.split_whitespace().last()?;
        let b = last.as_bytes();
        (b.len() == 4 && b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() && b[2].is_ascii_digit() && b[3].is_ascii_digit() && last != "RR73")
            .then(|| last.to_string())
    }

    pub fn is_cq(&self) -> bool {
        self.message.starts_with("CQ ")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub id: String,
    pub dial_hz: u64,
    pub mode: String,
    pub dx_call: String,
    pub report: String,
    pub tx_mode: String,
    pub tx_enabled: bool,
    pub transmitting: bool,
    pub decoding: bool,
    pub de_call: String,
    pub de_grid: String,
    pub dx_grid: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub id: String,
    pub time_off: Option<NaiveDateTime>,
    pub dx_call: String,
    pub dx_grid: String,
    pub tx_freq_hz: u64,
    pub mode: String,
    pub report_sent: String,
    pub report_rcvd: String,
    pub tx_power: String,
    pub comments: String,
    pub name: String,
    pub time_on: Option<NaiveDateTime>,
    pub operator: String,
    pub my_call: String,
    pub my_grid: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Heartbeat { id: String },
    Status(Status),
    Decode(Decode),
    Clear { id: String },
    Logged(Logged),
    /// A logged QSO as ADIF text: WSJT-X/JTDX "Logged ADIF" (type 12), or the plain
    /// ADIF datagram JTDX sends to its secondary UDP server.
    LoggedAdif(String),
    Closed { id: String },
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn bool(&mut self) -> Option<bool> {
        Some(self.u8()? != 0)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(self.u32()? as i32)
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
    fn i64(&mut self) -> Option<i64> {
        Some(self.u64()? as i64)
    }
    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_bits(self.u64()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u32()?;
        if n == 0xffff_ffff {
            return Some(String::new());
        }
        Some(String::from_utf8_lossy(self.take(n as usize)?).into_owned())
    }
    fn datetime(&mut self) -> Option<Option<NaiveDateTime>> {
        let jd = self.i64()?;
        let ms = self.u32()?;
        let spec = self.u8()?;
        if spec == 2 {
            self.i32()?;
        }
        // Julian day 2440588 = 1970-01-01
        let date = NaiveDate::from_ymd_opt(1970, 1, 1)?.checked_add_signed(CDuration::days(jd - 2_440_588));
        let time = NaiveTime::from_num_seconds_from_midnight_opt(ms / 1000, 0);
        Some(date.zip(time).map(|(d, t)| d.and_time(t)))
    }
}

pub fn parse(buf: &[u8]) -> Option<Event> {
    let mut r = Reader { b: buf, p: 0 };
    if buf.len() < 4 || u32::from_be_bytes(buf[..4].try_into().ok()?) != MAGIC {
        // Not the binary protocol: accept a plain ADIF record (JTDX secondary UDP, N1MM-style).
        let text = String::from_utf8_lossy(buf);
        let lower = text.to_ascii_lowercase();
        return (lower.contains("<call:") && lower.contains("<eor>")).then(|| Event::LoggedAdif(text.into_owned()));
    }
    r.u32()?;
    let _schema = r.u32()?;
    let kind = r.u32()?;
    let id = r.str()?;
    Some(match kind {
        0 => Event::Heartbeat { id },
        1 => Event::Status(Status {
            id,
            dial_hz: r.u64()?,
            mode: r.str()?,
            dx_call: r.str()?,
            report: r.str()?,
            tx_mode: r.str()?,
            tx_enabled: r.bool()?,
            transmitting: r.bool()?,
            decoding: r.bool()?,
            de_call: {
                r.u32()?;
                r.u32()?;
                r.str()?
            },
            de_grid: r.str()?,
            dx_grid: r.str()?,
        }),
        2 => Event::Decode(Decode {
            id,
            is_new: r.bool()?,
            time_ms: r.u32()?,
            snr: r.i32()?,
            dt: r.f64()?,
            df: r.u32()?,
            mode: r.str()?,
            message: r.str()?,
            low_confidence: r.bool().unwrap_or(false),
        }),
        3 => Event::Clear { id },
        5 => Event::Logged(Logged {
            id,
            time_off: r.datetime()?,
            dx_call: r.str()?,
            dx_grid: r.str()?,
            tx_freq_hz: r.u64()?,
            mode: r.str()?,
            report_sent: r.str()?,
            report_rcvd: r.str()?,
            tx_power: r.str()?,
            comments: r.str()?,
            name: r.str()?,
            time_on: r.datetime()?,
            operator: r.str().unwrap_or_default(),
            my_call: r.str().unwrap_or_default(),
            my_grid: r.str().unwrap_or_default(),
        }),
        6 => Event::Closed { id },
        12 => Event::LoggedAdif(r.str()?),
        _ => return None,
    })
}

struct Writer(Vec<u8>);
impl Writer {
    fn new(kind: u32, id: &str) -> Writer {
        let mut w = Writer(Vec::with_capacity(128));
        w.u32(MAGIC);
        w.u32(2);
        w.u32(kind);
        w.str(id);
        w
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_be_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
}

/// "Reply" message: makes WSJT-X/JTDX answer the given decode (like double-clicking it).
pub fn encode_reply(d: &Decode, modifiers: u8) -> Vec<u8> {
    let mut w = Writer::new(4, &d.id);
    w.u32(d.time_ms);
    w.u32(d.snr as u32);
    w.0.extend_from_slice(&d.dt.to_bits().to_be_bytes());
    w.u32(d.df);
    w.str(&d.mode);
    w.str(&d.message);
    w.0.push(d.low_confidence as u8);
    w.0.push(modifiers);
    w.0
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Listens on a UDP port on its own thread.
pub struct Listener {
    pub events: Receiver<Event>,
    socket: UdpSocket,
    peer: Arc<std::sync::Mutex<Option<SocketAddr>>>,
}

impl Listener {
    /// Listen on `port`. With `multicast` (e.g. 239.0.0.1), join that group too, sharing the
    /// port with other programs (GridTracker etc.), as WSJT-X/JTDX multicast intends.
    pub fn start(port: u16, notify: Notify) -> std::io::Result<Listener> {
        Self::start_with(port, None, notify)
    }

    pub fn start_with(port: u16, multicast: Option<std::net::Ipv4Addr>, notify: Notify) -> std::io::Result<Listener> {
        use socket2::{Domain, Protocol, Socket, Type};
        let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        if multicast.is_some() {
            s.set_reuse_address(true)?;
            // macOS/BSD: sharing a multicast port with GridTracker etc. also needs SO_REUSEPORT.
            #[cfg(unix)]
            s.set_reuse_port(true)?;
        }
        s.bind(&std::net::SocketAddr::from(([0, 0, 0, 0], port)).into())?;
        if let Some(group) = multicast {
            s.join_multicast_v4(&group, &std::net::Ipv4Addr::UNSPECIFIED)?;
            // JTDX/WSJT-X on the same machine may send the group out on loopback: join there too.
            let _ = s.join_multicast_v4(&group, &std::net::Ipv4Addr::LOCALHOST);
            s.set_multicast_loop_v4(true)?;
        }
        let socket: UdpSocket = s.into();
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        let rsock = socket.try_clone()?;
        let (tx, rx): (Sender<Event>, Receiver<Event>) = unbounded();
        let peer = Arc::new(std::sync::Mutex::new(None));
        let p2 = peer.clone();
        thread::Builder::new().name("wsjtx".into()).spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match rsock.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        if let Some(ev) = parse(&buf[..n]) {
                            *p2.lock().unwrap() = Some(from);
                            if tx.send(ev).is_err() {
                                return;
                            }
                            notify();
                        }
                    }
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                        if tx.is_empty() && Arc::strong_count(&p2) == 1 {
                            return; // listener dropped
                        }
                    }
                    Err(_) => {}
                }
            }
        })?;
        Ok(Listener { events: rx, socket, peer })
    }

    /// Ask WSJT-X/JTDX to call the station in this decode.
    pub fn reply(&self, d: &Decode) {
        if let Some(p) = *self.peer.lock().unwrap() {
            let _ = self.socket.send_to(&encode_reply(d, 0), p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_packet(msg: &str) -> Vec<u8> {
        let mut w = Writer::new(2, "WSJT-X");
        w.0.push(1);
        w.u32(51_000_000);
        w.u32((-12i32) as u32);
        w.0.extend_from_slice(&0.2f64.to_bits().to_be_bytes());
        w.u32(1500);
        w.str("~");
        w.str(msg);
        w.0.push(0);
        w.0.push(0);
        w.0
    }

    #[test]
    fn plain_adif_and_type12() {
        let a = b"<call:5>UN0GY <qso_date:8>20261130 <time_on:6>035645 <band:3>20m <mode:3>FT8 <eor>";
        assert!(matches!(parse(a), Some(Event::LoggedAdif(t)) if t.contains("UN0GY")));
        let mut w = Writer::new(12, "JTDX");
        w.str("<call:4>K1AB <qso_date:8>20261130 <time_on:4>0400 <band:3>40m <mode:2>CW <eor>");
        assert!(matches!(parse(&w.0), Some(Event::LoggedAdif(t)) if t.contains("K1AB")));
        assert!(parse(b"hello").is_none());
    }

    #[test]
    fn decodes() {
        let Some(Event::Decode(d)) = parse(&decode_packet("CQ DX VK9XY OH29")) else { panic!() };
        assert_eq!(d.snr, -12);
        assert_eq!(d.df, 1500);
        assert_eq!(d.caller().as_deref(), Some("VK9XY"));
        assert_eq!(d.grid().as_deref(), Some("OH29"));
        assert!(d.is_cq());
        let Some(Event::Decode(d)) = parse(&decode_packet("9V1ZV <JA1ABC> -10")) else { panic!() };
        assert_eq!(d.caller().as_deref(), Some("JA1ABC"));
        // reply round trip uses same layout as a decode
        let r = encode_reply(&d, 0);
        assert_eq!(&r[8..12], &4u32.to_be_bytes());
    }

    #[test]
    fn logged() {
        let mut w = Writer::new(5, "JTDX");
        let dt = |w: &mut Writer, jd: i64, ms: u32| {
            w.0.extend_from_slice(&jd.to_be_bytes());
            w.u32(ms);
            w.0.push(1);
        };
        dt(&mut w, 2_440_588 + 20_784, 3_600_000); // 2026-11-27 01:00
        for s in ["VK9XY", "OH29"] {
            w.str(s);
        }
        w.0.extend_from_slice(&14_074_000u64.to_be_bytes());
        for s in ["FT8", "-10", "-12", "100", "", "Gregg"] {
            w.str(s);
        }
        dt(&mut w, 2_440_588 + 20_784, 3_540_000);
        for s in ["9V1ZV", "9V1ZV", "OJ11"] {
            w.str(s);
        }
        let Some(Event::Logged(l)) = parse(&w.0) else { panic!() };
        assert_eq!(l.dx_call, "VK9XY");
        assert_eq!(l.time_on.unwrap().to_string(), "2026-11-27 00:59:00");
        assert_eq!(l.tx_freq_hz, 14_074_000);
        assert_eq!(l.report_rcvd, "-12");
    }
}
