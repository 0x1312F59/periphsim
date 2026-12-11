//! The device profile: what a simulated peripheral is, written as TOML.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::Error;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub transport: Transport,
    #[serde(default)]
    pub fields: IndexMap<String, FieldSpec>,
    pub frames: IndexMap<String, FrameSpec>,
    #[serde(default)]
    pub send: SendSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reply: Vec<ReplyRule>,
    #[serde(default)]
    pub faults: Faults,
    /// Directory relative paths (CSV files) are resolved against.
    #[serde(skip)]
    pub base_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Transport {
    /// Listen and push data to every client that connects (most "device as server" peripherals).
    TcpServer {
        bind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_clients: Option<usize>,
    },
    /// Connect out to the application (e.g. RFID readers in "client" mode) and keep reconnecting.
    TcpClient {
        connect: String,
        #[serde(default = "default_reconnect")]
        reconnect_ms: u64,
    },
    /// Send datagrams to `target`; replies go to whoever sent the request.
    Udp {
        #[serde(default = "default_udp_bind")]
        bind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// RS232 / RS485 through a real or virtual COM port. `port = "virtual"` creates a pseudo
    /// terminal on Linux/macOS (`"virtual:/tmp/ttyScale"` also symlinks it to a fixed path).
    Serial {
        port: String,
        #[serde(default = "default_baud")]
        baud: u32,
        #[serde(default = "default_data_bits")]
        data_bits: u8,
        #[serde(default)]
        parity: Parity,
        #[serde(default = "default_stop_bits")]
        stop_bits: u8,
        #[serde(default)]
        flow: Flow,
    },
}

fn default_reconnect() -> u64 {
    2000
}
fn default_udp_bind() -> String {
    "0.0.0.0:0".into()
}
fn default_baud() -> u32 {
    9600
}
fn default_data_bits() -> u8 {
    8
}
fn default_stop_bits() -> u8 {
    1
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Flow {
    #[default]
    None,
    Software,
    Hardware,
}

impl Transport {
    pub fn summary(&self) -> String {
        match self {
            Transport::TcpServer { bind, .. } => format!("TCP server {bind}"),
            Transport::TcpClient { connect, .. } => format!("TCP client -> {connect}"),
            Transport::Udp { bind, target } => match target {
                Some(t) => format!("UDP {bind} -> {t}"),
                None => format!("UDP {bind}"),
            },
            Transport::Serial { port, baud, data_bits, parity, stop_bits, .. } => {
                let p = match parity {
                    Parity::None => 'N',
                    Parity::Odd => 'O',
                    Parity::Even => 'E',
                };
                format!("Serial {port} {baud} {data_bits}{p}{stop_bits}")
            }
        }
    }
}

/// How a field gets its value. Every rendered frame advances every generator once.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "gen", rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldSpec {
    Const {
        value: toml::Value,
    },
    List {
        values: Vec<toml::Value>,
        #[serde(default)]
        order: Order,
    },
    /// Uniform random number. `decimals = 0` gives integers.
    Range {
        min: f64,
        max: f64,
        #[serde(default)]
        decimals: u32,
    },
    Counter {
        #[serde(default)]
        start: i64,
        #[serde(default = "one")]
        step: i64,
        /// Wraps back to `start` after passing `max`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<i64>,
    },
    /// Random hex string of `bytes` bytes (EPC, card UID, MAC...).
    Hex {
        bytes: usize,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        prefix: String,
    },
    /// Random EAN-13 with a valid check digit.
    Ean13 {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        prefix: String,
    },
    /// A load that is put on a scale, settles, stays, and is taken off again.
    /// Also exposes `<name>_stable` (true while idle or holding).
    Walk {
        #[serde(default)]
        rest: f64,
        min: f64,
        max: f64,
        /// Fraction of the remaining distance covered per frame.
        #[serde(default = "default_rate")]
        rate: f64,
        /// Random jitter (±) while the value is moving.
        #[serde(default)]
        noise: f64,
        /// Display resolution; values are rounded to it and "stable" means within it.
        #[serde(default = "default_resolution")]
        resolution: f64,
        /// Frames to stay stable on the load.
        #[serde(default = "default_hold")]
        hold: u32,
        /// Frames to stay at `rest` between loads.
        #[serde(default = "default_hold")]
        idle: u32,
    },
    /// Chooses `then` or `else` depending on another field (prefix `!` to negate).
    Pick {
        when: String,
        then: toml::Value,
        #[serde(rename = "else")]
        otherwise: toml::Value,
    },
    /// Local time, chrono format (`%H%M%S`, `%Y-%m-%d %H:%M:%S%.3f`...).
    Time {
        #[serde(default = "default_time_format")]
        format: String,
    },
    /// Values from one column of a CSV file (header row required).
    Csv {
        path: String,
        column: ColumnRef,
        #[serde(default)]
        order: Order,
    },
}

fn one() -> i64 {
    1
}
fn default_rate() -> f64 {
    0.35
}
fn default_resolution() -> f64 {
    0.1
}
fn default_hold() -> u32 {
    10
}
fn default_time_format() -> String {
    "%Y-%m-%d %H:%M:%S".into()
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Sequence,
    Random,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ColumnRef {
    Index(usize),
    Name(String),
}

/// A frame is either a text template or a list of byte tokens (see `frame.rs`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FrameSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SendSpec {
    #[serde(default)]
    pub mode: SendMode,
    #[serde(default = "default_interval")]
    pub interval_ms: u64,
    #[serde(default)]
    pub jitter_ms: u64,
    /// Frame used by the interval timer and the trigger button. Defaults to the first frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    /// Send one frame as soon as a peer connects.
    #[serde(default)]
    pub on_connect: bool,
    /// Stop the interval timer after this many frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}

fn default_interval() -> u64 {
    1000
}

impl Default for SendSpec {
    fn default() -> Self {
        SendSpec {
            mode: SendMode::Manual,
            interval_ms: 1000,
            jitter_ms: 0,
            frame: None,
            on_connect: false,
            count: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SendMode {
    /// Send on a timer.
    Interval,
    /// Only when triggered (button, API, reply rule).
    #[default]
    Manual,
}

/// When incoming bytes match `match`, answer with `frame`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReplyRule {
    /// `text:...`, `hex:...`, `regex:...` or `any`. Without a prefix it is text.
    #[serde(rename = "match")]
    pub pattern: String,
    pub frame: String,
    /// Simulated processing time of the device.
    #[serde(default)]
    pub delay_ms: u64,
}

/// Fault injection, applied to every outgoing frame. Can be changed while running.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Faults {
    /// Extra latency before each frame.
    pub delay_ms: u64,
    /// Random extra latency 0..jitter_ms.
    pub jitter_ms: u64,
    /// Probability (0..1) a frame is silently dropped.
    pub drop: f64,
    /// Probability a frame gets one random byte flipped.
    pub corrupt: f64,
    /// Probability random junk bytes are sent before a frame.
    pub garbage: f64,
    /// Send each frame in this many pieces (0 or 1 = whole).
    pub split: u32,
    /// Pause between pieces.
    pub split_gap_ms: u64,
}

impl Faults {
    pub fn is_active(&self) -> bool {
        self.delay_ms > 0
            || self.jitter_ms > 0
            || self.drop > 0.0
            || self.corrupt > 0.0
            || self.garbage > 0.0
            || self.split > 1
    }
}

impl Profile {
    /// Parses and validates a profile (frames compile, fields resolve, reply rules parse).
    pub fn from_toml(text: &str) -> Result<Profile, Error> {
        let profile: Profile = toml::from_str(text).map_err(|e| Error::new(format!("{e}")))?;
        profile.validate()?;
        Ok(profile)
    }

    pub fn load(path: &Path) -> Result<Profile, Error> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        let mut p = Profile::from_toml(&text).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        p.base_dir = path.parent().map(Path::to_path_buf);
        Ok(p)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::new("`name` must not be empty"));
        }
        if self.frames.is_empty() {
            return Err(Error::new("define at least one frame, e.g. [frames.main] text = \"...\""));
        }
        if let Some(f) = &self.send.frame
            && !self.frames.contains_key(f)
        {
            return Err(Error::new(format!("send.frame: unknown frame `{f}`")));
        }
        if self.send.mode == SendMode::Interval && self.send.interval_ms == 0 {
            return Err(Error::new("send.interval_ms must be > 0"));
        }
        for (i, r) in self.reply.iter().enumerate() {
            if !self.frames.contains_key(&r.frame) {
                return Err(Error::new(format!("reply[{i}]: unknown frame `{}`", r.frame)));
            }
            crate::matcher::Pattern::parse(&r.pattern).map_err(|e| Error::new(format!("reply[{i}]: {e}")))?;
        }
        let f = &self.faults;
        for (name, p) in [("drop", f.drop), ("corrupt", f.corrupt), ("garbage", f.garbage)] {
            if !(0.0..=1.0).contains(&p) {
                return Err(Error::new(format!("faults.{name} must be between 0 and 1")));
            }
        }
        // Compiling the renderer checks fields + frame templates against each other.
        crate::render::Renderer::new(self).map(|_| ())
    }

    /// The frame the timer and trigger button send.
    pub fn default_frame(&self) -> &str {
        self.send.frame.as_deref().or_else(|| self.frames.keys().next().map(String::as_str)).unwrap_or("main")
    }

    pub fn resolve_path(&self, p: &str) -> PathBuf {
        let path = PathBuf::from(p);
        match (&self.base_dir, path.is_relative()) {
            (Some(base), true) => base.join(path),
            _ => path,
        }
    }
}
