//! Transports: move bytes between a device and the outside world, report traffic, and keep
//! retrying (bind, connect, open) until the device is stopped.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use periphsim_core::Transport;
use periphsim_core::profile::{Flow, Parity};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::{Dir, LinkState, Tap};

pub(crate) type PeerId = u64;

pub(crate) enum TxCmd {
    /// `peer: None` = every connected peer (or the UDP target).
    Send {
        peer: Option<PeerId>,
        bytes: Vec<u8>,
    },
    Disconnect,
}

pub(crate) enum LinkEvent {
    Connected(PeerId),
    Disconnected(PeerId),
    Data(PeerId, Vec<u8>),
}

/// Serial port name for a network serial port: `rfc2217:127.0.0.1:4001`.
pub const RFC2217_PREFIX: &str = "rfc2217:";

const RETRY: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) async fn run(
    spec: Transport,
    tap: Tap,
    rx: mpsc::Receiver<TxCmd>,
    link: mpsc::Sender<LinkEvent>,
    cancel: CancellationToken,
) {
    let io = Io { tap, rx, link, cancel, next_peer: 1 };
    match spec {
        Transport::TcpServer { bind, max_clients } => tcp_server(io, bind, max_clients).await,
        Transport::TcpClient { connect, reconnect_ms } => {
            tcp_client(io, connect, Duration::from_millis(reconnect_ms.max(100))).await
        }
        Transport::Udp { bind, target } => udp(io, bind, target).await,
        Transport::Serial { port, baud, data_bits, parity, stop_bits, flow } => {
            serial(io, SerialCfg { port, baud, data_bits, parity, stop_bits, flow }).await
        }
    }
}

struct Io {
    tap: Tap,
    rx: mpsc::Receiver<TxCmd>,
    link: mpsc::Sender<LinkEvent>,
    cancel: CancellationToken,
    next_peer: PeerId,
}

impl Io {
    fn new_peer(&mut self) -> PeerId {
        self.next_peer += 1;
        self.next_peer
    }

    /// Waits while nothing is connected, discarding frames sent meanwhile.
    /// Returns false when the device is stopping.
    async fn idle(&mut self, d: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + d;
        loop {
            tokio::select! {
                _ = self.cancel.cancelled() => return false,
                _ = tokio::time::sleep_until(deadline) => return true,
                cmd = self.rx.recv() => match cmd {
                    None => return false,
                    Some(TxCmd::Send { .. }) => self.tap.dropped(),
                    Some(TxCmd::Disconnect) => {}
                },
            }
        }
    }
}

enum End {
    Stopping,
    Lost(String),
    Disconnect,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Shuttles bytes for a single-peer stream (TCP client, serial) until it ends.
async fn pump(io: &mut Io, stream: Box<dyn Stream>, peer: PeerId, label: &str) -> End {
    let (mut r, mut w) = tokio::io::split(stream);
    let mut buf = vec![0u8; 4096];
    loop {
        tokio::select! {
            _ = io.cancel.cancelled() => return End::Stopping,
            n = r.read(&mut buf) => match n {
                Ok(0) => return End::Lost("closed by the other side".into()),
                Ok(n) => {
                    io.tap.traffic(Dir::In, label, &buf[..n]);
                    let _ = io.link.send(LinkEvent::Data(peer, buf[..n].to_vec())).await;
                }
                Err(e) => return End::Lost(e.to_string()),
            },
            cmd = io.rx.recv() => match cmd {
                None => return End::Stopping,
                Some(TxCmd::Disconnect) => return End::Disconnect,
                Some(TxCmd::Send { bytes, .. }) => match timeout(WRITE_TIMEOUT, async { w.write_all(&bytes).await?; w.flush().await }).await {
                    Ok(Ok(())) => io.tap.traffic(Dir::Out, label, &bytes),
                    Ok(Err(e)) => return End::Lost(e.to_string()),
                    Err(_) => {
                        io.tap.dropped();
                        io.tap.log("write timed out, frame dropped (is anything reading the other end?)");
                    }
                },
            },
        }
    }
}

async fn tcp_client(mut io: Io, addr: String, retry: Duration) {
    loop {
        io.tap.state(LinkState::Waiting, format!("connecting to {addr}"));
        let res = tokio::select! {
            _ = io.cancel.cancelled() => return,
            r = timeout(Duration::from_secs(5), TcpStream::connect(&addr)) => r,
        };
        match res {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                let label = stream.peer_addr().map(|a| a.to_string()).unwrap_or_else(|_| addr.clone());
                let peer = io.new_peer();
                io.tap.peer_up(&label);
                io.tap.state(LinkState::Ready, format!("connected to {label}"));
                io.tap.log(format!("connected to {label}"));
                let _ = io.link.send(LinkEvent::Connected(peer)).await;
                let end = pump(&mut io, Box::new(stream), peer, &label).await;
                io.tap.peer_down(&label);
                let _ = io.link.send(LinkEvent::Disconnected(peer)).await;
                match end {
                    End::Stopping => return,
                    End::Lost(e) => io.tap.log(format!("connection to {label} lost: {e}")),
                    End::Disconnect => io.tap.log(format!("disconnected from {label} on request")),
                }
                io.tap.state(LinkState::Waiting, format!("reconnecting to {addr}"));
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => io.tap.state(
                LinkState::Waiting,
                format!("nothing listening on {addr}: start your server there, or use TCP server mode (retrying)"),
            ),
            Ok(Err(e)) => {
                io.tap.state(LinkState::Waiting, format!("cannot connect to {addr}: {e} (retrying)"));
            }
            Err(_) => io.tap.state(LinkState::Waiting, format!("connect to {addr} timed out (retrying)")),
        }
        if !io.idle(retry).await {
            return;
        }
    }
}

struct Client {
    writer: tokio::net::tcp::OwnedWriteHalf,
    label: String,
    reader: JoinHandle<()>,
}

async fn tcp_server(mut io: Io, bind: String, max_clients: Option<usize>) {
    let listener = loop {
        match TcpListener::bind(&bind).await {
            Ok(l) => break l,
            Err(e) => {
                io.tap.state(LinkState::Error, format!("cannot listen on {bind}: {e} (retrying)"));
                if !io.idle(RETRY).await {
                    return;
                }
            }
        }
    };
    let local = listener.local_addr().map(|a| a.to_string()).unwrap_or(bind);
    let waiting = |n: usize| {
        if n == 0 {
            format!("listening on {local}, no clients yet")
        } else {
            format!("listening on {local}, {n} client(s)")
        }
    };
    io.tap.state(LinkState::Waiting, waiting(0));
    let (int_tx, mut int_rx) = mpsc::channel::<(PeerId, Option<Vec<u8>>)>(256);
    let mut clients: HashMap<PeerId, Client> = HashMap::new();

    let drop_client = |io: &mut Io, clients: &mut HashMap<PeerId, Client>, id: PeerId| -> Option<String> {
        let c = clients.remove(&id)?;
        c.reader.abort();
        io.tap.peer_down(&c.label);
        Some(c.label)
    };

    loop {
        tokio::select! {
            _ = io.cancel.cancelled() => break,
            acc = listener.accept() => {
                let Ok((stream, addr)) = acc else { continue };
                let label = addr.to_string();
                if max_clients.is_some_and(|m| clients.len() >= m) {
                    io.tap.log(format!("refused {label}: max_clients reached"));
                    continue;
                }
                let _ = stream.set_nodelay(true);
                let (mut r, w) = stream.into_split();
                let id = io.new_peer();
                let tx = int_tx.clone();
                let reader = tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    loop {
                        match r.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if tx.send((id, Some(buf[..n].to_vec()))).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    let _ = tx.send((id, None)).await;
                });
                clients.insert(id, Client { writer: w, label: label.clone(), reader });
                io.tap.peer_up(&label);
                io.tap.log(format!("client {label} connected"));
                io.tap.state(LinkState::Ready, waiting(clients.len()));
                let _ = io.link.send(LinkEvent::Connected(id)).await;
            }
            Some((id, data)) = int_rx.recv() => match data {
                Some(bytes) => {
                    if let Some(c) = clients.get(&id) {
                        io.tap.traffic(Dir::In, &c.label, &bytes);
                        let _ = io.link.send(LinkEvent::Data(id, bytes)).await;
                    }
                }
                None => {
                    if let Some(label) = drop_client(&mut io, &mut clients, id) {
                        io.tap.log(format!("client {label} disconnected"));
                        let _ = io.link.send(LinkEvent::Disconnected(id)).await;
                    }
                    io.tap.state(if clients.is_empty() { LinkState::Waiting } else { LinkState::Ready }, waiting(clients.len()));
                }
            },
            cmd = io.rx.recv() => match cmd {
                None => break,
                Some(TxCmd::Disconnect) => {
                    let ids: Vec<_> = clients.keys().copied().collect();
                    for id in ids {
                        drop_client(&mut io, &mut clients, id);
                        let _ = io.link.send(LinkEvent::Disconnected(id)).await;
                    }
                    io.tap.log("dropped all clients on request");
                    io.tap.state(LinkState::Waiting, waiting(0));
                }
                Some(TxCmd::Send { peer, bytes }) => {
                    if clients.is_empty() {
                        io.tap.dropped();
                        continue;
                    }
                    let targets: Vec<PeerId> = clients.keys().copied().filter(|id| peer.is_none_or(|p| p == *id)).collect();
                    for id in targets {
                        let c = clients.get_mut(&id).unwrap();
                        match timeout(WRITE_TIMEOUT, c.writer.write_all(&bytes)).await {
                            Ok(Ok(())) => io.tap.traffic(Dir::Out, &c.label, &bytes),
                            _ => {
                                if let Some(label) = drop_client(&mut io, &mut clients, id) {
                                    io.tap.log(format!("client {label} dropped: write failed"));
                                    let _ = io.link.send(LinkEvent::Disconnected(id)).await;
                                }
                            }
                        }
                    }
                    io.tap.state(if clients.is_empty() { LinkState::Waiting } else { LinkState::Ready }, waiting(clients.len()));
                }
            },
        }
    }
    for (_, c) in clients {
        c.reader.abort();
    }
}

async fn udp(mut io: Io, bind: String, target: Option<String>) {
    let socket = loop {
        match UdpSocket::bind(&bind).await {
            Ok(s) => break s,
            Err(e) => {
                io.tap.state(LinkState::Error, format!("cannot bind UDP {bind}: {e} (retrying)"));
                if !io.idle(RETRY).await {
                    return;
                }
            }
        }
    };
    let target: Option<SocketAddr> = match &target {
        None => None,
        Some(t) => match tokio::net::lookup_host(t).await.ok().and_then(|mut a| a.next()) {
            Some(a) => Some(a),
            None => {
                io.tap.state(LinkState::Error, format!("cannot resolve UDP target {t}"));
                io.cancel.cancelled().await;
                return;
            }
        },
    };
    let local = socket.local_addr().map(|a| a.to_string()).unwrap_or(bind);
    let detail = match target {
        Some(t) => format!("UDP {local} -> {t}"),
        None => format!("UDP {local}, replying to senders"),
    };
    io.tap.state(LinkState::Ready, detail);
    let mut peers: HashMap<SocketAddr, PeerId> = HashMap::new();
    let mut addrs: HashMap<PeerId, SocketAddr> = HashMap::new();
    let mut buf = vec![0u8; 65_536];
    loop {
        tokio::select! {
            _ = io.cancel.cancelled() => return,
            r = socket.recv_from(&mut buf) => {
                let Ok((n, from)) = r else { continue };
                let id = match peers.get(&from) {
                    Some(id) => *id,
                    None => {
                        let id = io.new_peer();
                        peers.insert(from, id);
                        addrs.insert(id, from);
                        io.tap.peer_up(&from.to_string());
                        let _ = io.link.send(LinkEvent::Connected(id)).await;
                        id
                    }
                };
                io.tap.traffic(Dir::In, &from.to_string(), &buf[..n]);
                let _ = io.link.send(LinkEvent::Data(id, buf[..n].to_vec())).await;
            }
            cmd = io.rx.recv() => match cmd {
                None => return,
                Some(TxCmd::Disconnect) => {
                    peers.clear();
                    addrs.clear();
                    io.tap.clear_peers();
                }
                Some(TxCmd::Send { peer, bytes }) => {
                    let dests: Vec<SocketAddr> = match peer {
                        Some(p) => addrs.get(&p).copied().into_iter().collect(),
                        None => match target {
                            Some(t) => vec![t],
                            None => addrs.values().copied().collect(),
                        },
                    };
                    if dests.is_empty() {
                        io.tap.dropped();
                    }
                    for d in dests {
                        match socket.send_to(&bytes, d).await {
                            Ok(_) => io.tap.traffic(Dir::Out, &d.to_string(), &bytes),
                            Err(e) => io.tap.log(format!("UDP send to {d} failed: {e}")),
                        }
                    }
                }
            },
        }
    }
}

struct SerialCfg {
    port: String,
    baud: u32,
    data_bits: u8,
    parity: Parity,
    stop_bits: u8,
    flow: Flow,
}

impl SerialCfg {
    fn line(&self) -> String {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Odd => 'O',
            Parity::Even => 'E',
        };
        format!("{} {}{}{}", self.baud, self.data_bits, p, self.stop_bits)
    }
}

async fn serial(mut io: Io, cfg: SerialCfg) {
    if let Some(addr) = rfc2217_addr(&cfg.port, cfg!(windows)) {
        return rfc2217_server(io, &cfg, addr).await;
    }
    loop {
        match open_serial(&cfg) {
            Ok((stream, label, detail)) => {
                let peer = io.new_peer();
                io.tap.peer_up(&label);
                io.tap.state(LinkState::Ready, detail);
                let _ = io.link.send(LinkEvent::Connected(peer)).await;
                let end = pump(&mut io, stream, peer, &label).await;
                io.tap.peer_down(&label);
                let _ = io.link.send(LinkEvent::Disconnected(peer)).await;
                match end {
                    End::Stopping => return,
                    End::Lost(e) => io.tap.state(LinkState::Error, format!("{label}: {e} (reopening)")),
                    End::Disconnect => io.tap.log(format!("{label} closed on request, reopening")),
                }
            }
            Err(e) => io.tap.state(LinkState::Error, format!("{e} (retrying)")),
        }
        if !io.idle(RETRY).await {
            return;
        }
    }
}

/// The opened port, its label in the peer list, and the status line.
type Opened = (Box<dyn Stream>, String, String);

fn open_serial(cfg: &SerialCfg) -> Result<Opened, String> {
    if let Some(rest) = cfg.port.strip_prefix("virtual") {
        let link = rest.strip_prefix(':').filter(|s| !s.is_empty());
        return open_virtual(link);
    }
    use tokio_serial::SerialPortBuilderExt;
    let builder = tokio_serial::new(&cfg.port, cfg.baud)
        .data_bits(match cfg.data_bits {
            5 => tokio_serial::DataBits::Five,
            6 => tokio_serial::DataBits::Six,
            7 => tokio_serial::DataBits::Seven,
            _ => tokio_serial::DataBits::Eight,
        })
        .parity(match cfg.parity {
            Parity::None => tokio_serial::Parity::None,
            Parity::Odd => tokio_serial::Parity::Odd,
            Parity::Even => tokio_serial::Parity::Even,
        })
        .stop_bits(if cfg.stop_bits == 2 { tokio_serial::StopBits::Two } else { tokio_serial::StopBits::One })
        .flow_control(match cfg.flow {
            Flow::None => tokio_serial::FlowControl::None,
            Flow::Software => tokio_serial::FlowControl::Software,
            Flow::Hardware => tokio_serial::FlowControl::Hardware,
        });
    let stream = builder.open_native_async().map_err(|e| format!("cannot open {}: {e}", cfg.port))?;
    Ok((Box::new(stream), cfg.port.clone(), format!("{} open, {}", cfg.port, cfg.line())))
}

#[cfg(unix)]
fn open_virtual(link: Option<&str>) -> Result<Opened, String> {
    let pty = crate::pty::Pty::open(link).map_err(|e| format!("cannot create virtual port: {e}"))?;
    let path = pty.path.clone();
    let shown = link.map(str::to_string).unwrap_or_else(|| path.clone());
    let detail = match link {
        Some(l) => format!("virtual port ready: open {l} (-> {path}) in your application"),
        None => format!("virtual port ready: open {path} in your application"),
    };
    Ok((Box::new(pty), shown, detail))
}

#[cfg(not(unix))]
fn open_virtual(_link: Option<&str>) -> Result<Opened, String> {
    Err("Windows has no virtual COM ports without a driver: use port \"rfc2217:127.0.0.1:4001\" and open \
         rfc2217://127.0.0.1:4001 in your application, or connect two USB-serial adapters with a null-modem cable"
        .into())
}

/// The address to serve RFC 2217 on, if the port is a network serial port. On Windows, where a
/// virtual COM port would need a driver, `virtual` becomes one on a free local TCP port.
fn rfc2217_addr(port: &str, windows: bool) -> Option<String> {
    if let Some(addr) = port.strip_prefix(RFC2217_PREFIX) {
        return Some(addr.trim_start_matches("//").to_string());
    }
    (windows && (port == "virtual" || port.starts_with("virtual:"))).then(|| "127.0.0.1:0".to_string())
}

/// A serial device shared over TCP with RFC 2217, so applications open it as
/// `rfc2217://host:port` without a virtual COM port driver. One client at a time, like a COM port.
async fn rfc2217_server(mut io: Io, cfg: &SerialCfg, bind: String) {
    use crate::rfc2217::{Line, Session, escape};
    let listener = loop {
        match TcpListener::bind(&bind).await {
            Ok(l) => break l,
            Err(e) => {
                io.tap.state(LinkState::Error, format!("cannot listen on {bind}: {e} (retrying)"));
                if !io.idle(RETRY).await {
                    return;
                }
            }
        }
    };
    let local = listener.local_addr().map(|a| a.to_string()).unwrap_or(bind);
    let device = Line::new(cfg.baud, cfg.data_bits, cfg.parity, cfg.stop_bits);
    let waiting = format!("network serial port ready: open rfc2217://{local} in your application ({})", cfg.line());
    io.tap.state(LinkState::Waiting, waiting.clone());
    loop {
        let (stream, addr) = tokio::select! {
            _ = io.cancel.cancelled() => return,
            acc = listener.accept() => match acc {
                Ok(a) => a,
                Err(_) => continue,
            },
            cmd = io.rx.recv() => match cmd {
                None => return,
                Some(TxCmd::Send { .. }) => { io.tap.dropped(); continue }
                Some(TxCmd::Disconnect) => continue,
            },
        };
        let _ = stream.set_nodelay(true);
        let label = addr.to_string();
        let (mut r, mut w) = stream.into_split();
        let mut session = Session::new(device, cfg.flow);
        let peer = io.new_peer();
        io.tap.peer_up(&label);
        io.tap.log(format!("client {label} opened the port"));
        io.tap.state(LinkState::Ready, format!("rfc2217://{local} opened by {label} ({})", cfg.line()));
        let _ = io.link.send(LinkEvent::Connected(peer)).await;
        let mut buf = vec![0u8; 4096];
        let end = match timeout(WRITE_TIMEOUT, w.write_all(&session.greeting())).await {
            Ok(Ok(())) => loop {
                tokio::select! {
                    _ = io.cancel.cancelled() => break End::Stopping,
                    // A second application: a COM port can only be open once.
                    acc = listener.accept() => if let Ok((other, a)) = acc {
                        drop(other);
                        io.tap.log(format!("refused {a}: the port is already open by {label}"));
                    },
                    n = r.read(&mut buf) => match n {
                        Ok(0) => break End::Lost("closed by the application".into()),
                        Err(e) => break End::Lost(e.to_string()),
                        Ok(n) => {
                            let fed = session.feed(&buf[..n]);
                            for note in fed.notes {
                                io.tap.log(note);
                            }
                            if !fed.reply.is_empty()
                                && !matches!(timeout(WRITE_TIMEOUT, w.write_all(&fed.reply)).await, Ok(Ok(())))
                            {
                                break End::Lost("write failed".into());
                            }
                            if !fed.data.is_empty() {
                                io.tap.traffic(Dir::In, &label, &fed.data);
                                let _ = io.link.send(LinkEvent::Data(peer, fed.data)).await;
                            }
                        }
                    },
                    cmd = io.rx.recv() => match cmd {
                        None => break End::Stopping,
                        Some(TxCmd::Disconnect) => break End::Disconnect,
                        Some(TxCmd::Send { bytes, .. }) => match timeout(WRITE_TIMEOUT, w.write_all(&escape(&bytes))).await {
                            Ok(Ok(())) => io.tap.traffic(Dir::Out, &label, &bytes),
                            Ok(Err(e)) => break End::Lost(e.to_string()),
                            Err(_) => {
                                io.tap.dropped();
                                io.tap.log("write timed out, frame dropped (is the application reading?)");
                            }
                        },
                    },
                }
            },
            _ => End::Lost("could not greet the client".into()),
        };
        io.tap.peer_down(&label);
        let _ = io.link.send(LinkEvent::Disconnected(peer)).await;
        match end {
            End::Stopping => return,
            End::Lost(e) => io.tap.log(format!("client {label} closed the port: {e}")),
            End::Disconnect => io.tap.log(format!("dropped {label} on request")),
        }
        io.tap.state(LinkState::Waiting, waiting.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::rfc2217_addr;

    #[test]
    fn network_serial_ports() {
        assert_eq!(rfc2217_addr("rfc2217:0.0.0.0:4001", false).as_deref(), Some("0.0.0.0:4001"));
        assert_eq!(rfc2217_addr("rfc2217://127.0.0.1:4001", true).as_deref(), Some("127.0.0.1:4001"));
        assert_eq!(rfc2217_addr("virtual", true).as_deref(), Some("127.0.0.1:0"));
        assert_eq!(rfc2217_addr("virtual", false), None);
        assert_eq!(rfc2217_addr("COM3", true), None);
    }
}
