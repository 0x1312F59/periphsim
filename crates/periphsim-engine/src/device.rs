//! One running device: timer, triggers, reply rules, and the fault-injecting writer.

use std::collections::HashMap;
use std::time::Duration;

use periphsim_core::matcher::Pattern;
use periphsim_core::profile::SendMode;
use periphsim_core::{Faults, Profile, Renderer};
use rand::RngExt;
use rand::rngs::StdRng;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, sleep_until};
use tokio_util::sync::CancellationToken;

use crate::transport::{self, LinkEvent, PeerId, TxCmd};
use crate::{Command, DeviceId, LinkState, Tap};

/// Bytes kept per peer while waiting for a reply rule to match.
const MAX_RX_BUFFER: usize = 4096;

pub(crate) struct DeviceCtx {
    #[allow(dead_code)]
    pub id: DeviceId,
    pub profile: Profile,
    pub overrides: HashMap<String, String>,
    pub faults: Faults,
    pub tap: Tap,
    pub cmd_rx: mpsc::UnboundedReceiver<Command>,
    pub cancel: CancellationToken,
}

struct Out {
    peer: Option<PeerId>,
    bytes: Vec<u8>,
    delay: Duration,
    /// Raw sends from the user bypass fault injection.
    raw: bool,
}

pub(crate) async fn run(ctx: DeviceCtx) {
    let DeviceCtx { profile, mut overrides, faults, tap, mut cmd_rx, cancel, .. } = ctx;
    let mut renderer = match Renderer::new(&profile) {
        Ok(r) => r,
        Err(e) => {
            tap.state(LinkState::Error, format!("invalid profile: {e}"));
            tap.error(format!("invalid profile: {e}"));
            return;
        }
    };
    let rules: Vec<(Pattern, String, Duration)> = profile
        .reply
        .iter()
        .filter_map(|r| {
            Pattern::parse(&r.pattern).ok().map(|p| (p, r.frame.clone(), Duration::from_millis(r.delay_ms)))
        })
        .collect();

    let (tx_cmd, tx_rx) = mpsc::channel::<TxCmd>(256);
    let (link_tx, mut link_rx) = mpsc::channel::<LinkEvent>(256);
    tokio::spawn(transport::run(profile.transport.clone(), tap.clone(), tx_rx, link_tx, cancel.child_token()));

    let (out_tx, out_rx) = mpsc::unbounded_channel::<Out>();
    let (faults_tx, faults_rx) = watch::channel(faults);
    tokio::spawn(writer(out_rx, tx_cmd.clone(), faults_rx, tap.clone(), cancel.child_token()));

    let default_frame = profile.default_frame().to_string();
    let send = profile.send.clone();
    let interval = Duration::from_millis(send.interval_ms.max(1));
    let mut rng: StdRng = rand::make_rng();
    let jitter = |rng: &mut StdRng| {
        if send.jitter_ms > 0 { Duration::from_millis(rng.random_range(0..=send.jitter_ms)) } else { Duration::ZERO }
    };
    let mut next_tick = Instant::now() + interval;
    let mut ticks: u64 = 0;
    let mut buffers: HashMap<PeerId, Vec<u8>> = HashMap::new();
    let no_fields = HashMap::new();

    let render = |renderer: &mut Renderer,
                  overrides: &HashMap<String, String>,
                  frame: &str,
                  oneshot: &HashMap<String, String>| {
        match renderer.render(frame, overrides, oneshot) {
            Ok((bytes, values)) => {
                tap.values(values.into_iter().map(|(k, v)| (k, v.to_string())).collect());
                Some(bytes)
            }
            Err(e) => {
                tap.error(format!("frame `{frame}`: {e}"));
                None
            }
        }
    };

    loop {
        let timer_on = send.mode == SendMode::Interval && send.count.is_none_or(|c| ticks < c);
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = sleep_until(next_tick), if timer_on => {
                ticks += 1;
                let now = Instant::now();
                next_tick += interval + jitter(&mut rng);
                if next_tick < now {
                    next_tick = now + interval;
                }
                if let Some(bytes) = render(&mut renderer, &overrides, &default_frame, &no_fields) {
                    let _ = out_tx.send(Out { peer: None, bytes, delay: Duration::ZERO, raw: false });
                }
            }
            Some(cmd) = cmd_rx.recv() => match cmd {
                Command::Trigger(t) => {
                    let frame = t.frame.as_deref().unwrap_or(&default_frame);
                    for _ in 0..t.count.max(1) {
                        if let Some(bytes) = render(&mut renderer, &overrides, frame, &t.fields) {
                            let _ = out_tx.send(Out { peer: None, bytes, delay: Duration::ZERO, raw: false });
                        }
                    }
                }
                Command::SendRaw(bytes) => {
                    let _ = out_tx.send(Out { peer: None, bytes, delay: Duration::ZERO, raw: true });
                }
                Command::SetOverrides(o) => overrides = o,
                Command::SetFaults(f) => {
                    let _ = faults_tx.send(f);
                }
                Command::Disconnect => {
                    let _ = tx_cmd.send(TxCmd::Disconnect).await;
                }
            },
            Some(ev) = link_rx.recv() => match ev {
                LinkEvent::Connected(peer) => {
                    if send.on_connect
                        && let Some(bytes) = render(&mut renderer, &overrides, &default_frame, &no_fields)
                    {
                        let _ = out_tx.send(Out { peer: Some(peer), bytes, delay: Duration::ZERO, raw: false });
                    }
                }
                LinkEvent::Disconnected(peer) => {
                    buffers.remove(&peer);
                }
                LinkEvent::Data(peer, data) => {
                    if rules.is_empty() {
                        continue;
                    }
                    let buf = buffers.entry(peer).or_default();
                    buf.extend_from_slice(&data);
                    // Answer every complete request in the buffer, earliest match first.
                    while let Some((end, frame, delay)) = rules
                        .iter()
                        .filter_map(|(p, f, d)| p.find(buf).map(|end| (end, f, *d)))
                        .min_by_key(|(end, _, _)| *end)
                    {
                        let frame = frame.clone();
                        buf.drain(..end);
                        if let Some(bytes) = render(&mut renderer, &overrides, &frame, &no_fields) {
                            let _ = out_tx.send(Out { peer: Some(peer), bytes, delay, raw: false });
                        }
                    }
                    if buf.len() > MAX_RX_BUFFER {
                        let cut = buf.len() - MAX_RX_BUFFER;
                        buf.drain(..cut);
                    }
                }
            },
        }
    }
    tap.state(LinkState::Stopped, "stopped");
    tap.clear_peers();
}

async fn writer(
    mut rx: mpsc::UnboundedReceiver<Out>,
    tx: mpsc::Sender<TxCmd>,
    faults: watch::Receiver<Faults>,
    tap: Tap,
    cancel: CancellationToken,
) {
    let mut rng: StdRng = rand::make_rng();
    loop {
        let out = tokio::select! {
            _ = cancel.cancelled() => return,
            o = rx.recv() => match o { Some(o) => o, None => return },
        };
        let f = if out.raw { Faults::default() } else { faults.borrow().clone() };
        let mut delay = out.delay + Duration::from_millis(f.delay_ms);
        if f.jitter_ms > 0 {
            delay += Duration::from_millis(rng.random_range(0..=f.jitter_ms));
        }
        if !delay.is_zero() {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = sleep(delay) => {}
            }
        }
        let mut bytes = out.bytes;
        if f.drop > 0.0 && rng.random_bool(f.drop) {
            tap.dropped();
            tap.log("fault: frame dropped");
            continue;
        }
        if f.corrupt > 0.0 && rng.random_bool(f.corrupt) && !bytes.is_empty() {
            let i = rng.random_range(0..bytes.len());
            bytes[i] ^= 1 << rng.random_range(0..8);
            tap.log(format!("fault: flipped a bit in byte {i}"));
        }
        if f.garbage > 0.0 && rng.random_bool(f.garbage) {
            let n = rng.random_range(1..=8);
            let junk: Vec<u8> = (0..n).map(|_| rng.random()).collect();
            tap.log(format!("fault: {n} junk byte(s) before the frame"));
            bytes.splice(0..0, junk);
        }
        if !out.raw {
            tap.frame_sent();
        }
        let pieces = f.split.max(1).min(bytes.len().max(1) as u32) as usize;
        if pieces <= 1 {
            let _ = tx.send(TxCmd::Send { peer: out.peer, bytes }).await;
            continue;
        }
        let size = bytes.len().div_ceil(pieces);
        let gap = Duration::from_millis(f.split_gap_ms.max(1));
        let chunks: Vec<Vec<u8>> = bytes.chunks(size).map(<[u8]>::to_vec).collect();
        let last = chunks.len() - 1;
        for (i, chunk) in chunks.into_iter().enumerate() {
            let _ = tx.send(TxCmd::Send { peer: out.peer, bytes: chunk }).await;
            if i < last {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = sleep(gap) => {}
                }
            }
        }
    }
}
