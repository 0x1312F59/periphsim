//! periphsim-engine: runs device profiles on real sockets and serial ports.
//!
//! The [`Engine`] owns a set of devices. Each started device is a tokio task that renders frames
//! and hands them to its transport task. Everything observable (traffic, field values, logs) is
//! published on a broadcast channel; status counters are kept in a shared struct the UI can poll.

pub mod api;
mod device;
#[cfg(unix)]
mod pty;
mod rfc2217;
mod transport;
pub use transport::RFC2217_PREFIX;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Local};
use indexmap::IndexMap;
use periphsim_core::{Faults, Profile};
use serde::Serialize;
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

pub type DeviceId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Stopped,
    /// Started, but not usable yet (connecting, waiting for a client...).
    Waiting,
    Ready,
    Error,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceStatus {
    pub state: LinkState,
    pub detail: String,
    pub peers: Vec<String>,
    pub frames_sent: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub dropped: u64,
}

impl Default for DeviceStatus {
    fn default() -> Self {
        DeviceStatus {
            state: LinkState::Stopped,
            detail: "stopped".into(),
            peers: vec![],
            frames_sent: 0,
            bytes_sent: 0,
            bytes_received: 0,
            dropped: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    In,
    Out,
}

#[derive(Clone, Debug)]
pub enum Event {
    Traffic {
        device: DeviceId,
        dir: Dir,
        peer: String,
        bytes: Vec<u8>,
        at: DateTime<Local>,
    },
    /// Values that went into the last rendered frame.
    Values {
        device: DeviceId,
        values: Vec<(String, String)>,
    },
    Log {
        device: DeviceId,
        error: bool,
        message: String,
        at: DateTime<Local>,
    },
}

/// Send one or more frames now.
#[derive(Clone, Debug, Default)]
pub struct Trigger {
    /// Frame to send; the profile's default frame when `None`.
    pub frame: Option<String>,
    /// One-shot field values for these frames only.
    pub fields: HashMap<String, String>,
    pub count: u32,
}

pub(crate) enum Command {
    Trigger(Trigger),
    SendRaw(Vec<u8>),
    SetOverrides(HashMap<String, String>),
    SetFaults(Faults),
    Disconnect,
}

struct Slot {
    profile: Profile,
    overrides: HashMap<String, String>,
    faults: Faults,
    status: Arc<Mutex<DeviceStatus>>,
    run: Option<Running>,
}

struct Running {
    cmd: mpsc::UnboundedSender<Command>,
    cancel: CancellationToken,
}

/// Thread-safe handle; clone it freely (GUI thread, API server, CLI).
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    rt: Handle,
    devices: Mutex<IndexMap<DeviceId, Slot>>,
    next_id: AtomicU64,
    events: broadcast::Sender<Event>,
}

pub type Result<T> = std::result::Result<T, String>;

impl Engine {
    pub fn new(rt: Handle) -> Engine {
        let (events, _) = broadcast::channel(16_384);
        Engine {
            inner: Arc::new(Inner { rt, devices: Mutex::new(IndexMap::new()), next_id: AtomicU64::new(1), events }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    fn devices(&self) -> std::sync::MutexGuard<'_, IndexMap<DeviceId, Slot>> {
        self.inner.devices.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds a (stopped) device. Names are made unique by appending a number.
    pub fn add(&self, mut profile: Profile) -> DeviceId {
        let mut devices = self.devices();
        profile.name = unique_name(&devices, &profile.name, None);
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let faults = profile.faults.clone();
        devices.insert(id, Slot { profile, overrides: HashMap::new(), faults, status: Default::default(), run: None });
        id
    }

    pub fn remove(&self, id: DeviceId) {
        if let Some(slot) = self.devices().shift_remove(&id)
            && let Some(run) = slot.run
        {
            run.cancel.cancel();
        }
    }

    /// Swaps the profile of a device, restarting it if it was running.
    pub fn replace(&self, id: DeviceId, mut profile: Profile) -> Result<()> {
        let was_running = {
            let mut devices = self.devices();
            profile.name = unique_name(&devices, &profile.name, Some(id));
            let slot = devices.get_mut(&id).ok_or("no such device")?;
            slot.faults = profile.faults.clone();
            slot.profile = profile;
            slot.run.is_some()
        };
        if was_running {
            self.stop(id);
            self.start(id)?;
        }
        Ok(())
    }

    pub fn start(&self, id: DeviceId) -> Result<()> {
        let mut devices = self.devices();
        let slot = devices.get_mut(&id).ok_or("no such device")?;
        if slot.run.is_some() {
            return Ok(());
        }
        let (cmd, cmd_rx) = mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        {
            let mut st = slot.status.lock().unwrap_or_else(|e| e.into_inner());
            *st = DeviceStatus { state: LinkState::Waiting, detail: "starting".into(), ..Default::default() };
        }
        let ctx = device::DeviceCtx {
            id,
            profile: slot.profile.clone(),
            overrides: slot.overrides.clone(),
            faults: slot.faults.clone(),
            tap: Tap { id, events: self.inner.events.clone(), status: slot.status.clone() },
            cmd_rx,
            cancel: cancel.clone(),
        };
        self.inner.rt.spawn(device::run(ctx));
        slot.run = Some(Running { cmd, cancel });
        Ok(())
    }

    pub fn stop(&self, id: DeviceId) {
        let mut devices = self.devices();
        if let Some(slot) = devices.get_mut(&id)
            && let Some(run) = slot.run.take()
        {
            run.cancel.cancel();
            let mut st = slot.status.lock().unwrap_or_else(|e| e.into_inner());
            st.state = LinkState::Stopped;
            st.detail = "stopped".into();
            st.peers.clear();
        }
    }

    pub fn stop_all(&self) {
        for id in self.ids() {
            self.stop(id);
        }
    }

    pub fn ids(&self) -> Vec<DeviceId> {
        self.devices().keys().copied().collect()
    }

    pub fn profile(&self, id: DeviceId) -> Option<Profile> {
        self.devices().get(&id).map(|s| s.profile.clone())
    }

    pub fn is_running(&self, id: DeviceId) -> bool {
        self.devices().get(&id).is_some_and(|s| s.run.is_some())
    }

    pub fn status(&self, id: DeviceId) -> Option<DeviceStatus> {
        self.devices().get(&id).map(|s| s.status.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// Finds a device by id, exact name, or slug (`"RFID reader (client)"` → `rfid-reader-client`).
    pub fn find(&self, key: &str) -> Option<DeviceId> {
        let devices = self.devices();
        if let Ok(id) = key.parse::<DeviceId>()
            && devices.contains_key(&id)
        {
            return Some(id);
        }
        devices
            .iter()
            .find(|(_, s)| s.profile.name == key || slug(&s.profile.name) == key.to_lowercase())
            .map(|(id, _)| *id)
    }

    fn command(&self, id: DeviceId, cmd: Command) -> Result<()> {
        let devices = self.devices();
        let slot = devices.get(&id).ok_or("no such device")?;
        let run = slot.run.as_ref().ok_or("device is not running")?;
        run.cmd.send(cmd).map_err(|_| "device task has stopped".to_string())
    }

    pub fn trigger(&self, id: DeviceId, trigger: Trigger) -> Result<()> {
        if let Some(f) = &trigger.frame
            && !self.profile(id).is_some_and(|p| p.frames.contains_key(f))
        {
            return Err(format!("unknown frame `{f}`"));
        }
        self.command(id, Command::Trigger(trigger))
    }

    pub fn send_raw(&self, id: DeviceId, bytes: Vec<u8>) -> Result<()> {
        self.command(id, Command::SendRaw(bytes))
    }

    /// Drops current connections (clients reconnect / client mode redials).
    pub fn disconnect(&self, id: DeviceId) -> Result<()> {
        self.command(id, Command::Disconnect)
    }

    /// Sets (`Some`) or clears (`None`) a sticky field override; kept across restarts.
    pub fn set_override(&self, id: DeviceId, field: &str, value: Option<String>) {
        let overrides = {
            let mut devices = self.devices();
            let Some(slot) = devices.get_mut(&id) else { return };
            match value {
                Some(v) => slot.overrides.insert(field.to_string(), v),
                None => slot.overrides.remove(field),
            };
            slot.overrides.clone()
        };
        let _ = self.command(id, Command::SetOverrides(overrides));
    }

    pub fn overrides(&self, id: DeviceId) -> HashMap<String, String> {
        self.devices().get(&id).map(|s| s.overrides.clone()).unwrap_or_default()
    }

    pub fn set_faults(&self, id: DeviceId, faults: Faults) {
        if let Some(slot) = self.devices().get_mut(&id) {
            slot.faults = faults.clone();
        }
        let _ = self.command(id, Command::SetFaults(faults));
    }

    pub fn faults(&self, id: DeviceId) -> Faults {
        self.devices().get(&id).map(|s| s.faults.clone()).unwrap_or_default()
    }
}

fn unique_name(devices: &IndexMap<DeviceId, Slot>, name: &str, except: Option<DeviceId>) -> String {
    let taken = |n: &str| devices.iter().any(|(id, s)| Some(*id) != except && s.profile.name == n);
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap()
}

/// URL-friendly device name.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Serial ports the OS reports (COMx on Windows, /dev/tty* on Unix).
pub fn serial_ports() -> Vec<String> {
    tokio_serial::available_ports().map(|v| v.into_iter().map(|p| p.port_name).collect()).unwrap_or_default()
}

/// What a device and its transport use to report status and traffic.
#[derive(Clone)]
pub(crate) struct Tap {
    pub id: DeviceId,
    events: broadcast::Sender<Event>,
    status: Arc<Mutex<DeviceStatus>>,
}

impl Tap {
    fn with<R>(&self, f: impl FnOnce(&mut DeviceStatus) -> R) -> R {
        f(&mut self.status.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn state(&self, state: LinkState, detail: impl Into<String>) {
        let detail = detail.into();
        self.with(|s| {
            s.state = state;
            s.detail = detail;
        });
    }

    pub fn peer_up(&self, label: &str) {
        self.with(|s| s.peers.push(label.to_string()));
    }

    pub fn peer_down(&self, label: &str) {
        self.with(|s| {
            if let Some(i) = s.peers.iter().position(|p| p == label) {
                s.peers.remove(i);
            }
        });
    }

    pub fn clear_peers(&self) {
        self.with(|s| s.peers.clear());
    }

    pub fn traffic(&self, dir: Dir, peer: &str, bytes: &[u8]) {
        self.with(|s| match dir {
            Dir::In => s.bytes_received += bytes.len() as u64,
            Dir::Out => s.bytes_sent += bytes.len() as u64,
        });
        let _ = self.events.send(Event::Traffic {
            device: self.id,
            dir,
            peer: peer.to_string(),
            bytes: bytes.to_vec(),
            at: Local::now(),
        });
    }

    pub fn frame_sent(&self) {
        self.with(|s| s.frames_sent += 1);
    }

    pub fn dropped(&self) {
        self.with(|s| s.dropped += 1);
    }

    pub fn values(&self, values: Vec<(String, String)>) {
        let _ = self.events.send(Event::Values { device: self.id, values });
    }

    pub fn log(&self, message: impl Into<String>) {
        let _ =
            self.events.send(Event::Log { device: self.id, error: false, message: message.into(), at: Local::now() });
    }

    pub fn error(&self, message: impl Into<String>) {
        let _ =
            self.events.send(Event::Log { device: self.id, error: true, message: message.into(), at: Local::now() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("RFID reader (client mode)"), "rfid-reader-client-mode");
        assert_eq!(slug("  Scale #2 "), "scale-2");
    }
}
