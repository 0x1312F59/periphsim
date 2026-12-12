//! End-to-end tests over real sockets (and a pseudo terminal on Unix).

use std::collections::HashMap;
use std::time::Duration;

use periphsim_core::checksum::Algo;
use periphsim_core::{Faults, Profile, presets};
use periphsim_engine::{Engine, LinkState, Trigger};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn preset_with(id: &str, edit: impl FnOnce(&mut Profile)) -> Profile {
    let mut p = presets::get(id).unwrap().profile();
    edit(&mut p);
    p
}

async fn wait_state(engine: &Engine, id: u64, want: LinkState) {
    for _ in 0..200 {
        if engine.status(id).unwrap().state == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("device never reached {want:?}: {:?}", engine.status(id));
}

async fn wait_listening(engine: &Engine, id: u64) {
    for _ in 0..200 {
        if engine.status(id).unwrap().detail.starts_with("listening") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("server never listened: {:?}", engine.status(id));
}

/// Same logic as the Python parser the RFID backend uses: [len][3 header][EPC][2 checksum].
fn parse_uhf(frame: &[u8]) -> String {
    assert_eq!(frame[0] as usize + 1, frame.len());
    let crc = Algo::Crc16Mcrf4xx.compute(&frame[..frame.len() - 2]);
    assert_eq!(frame[frame.len() - 2..], [(crc & 0xFF) as u8, (crc >> 8) as u8], "bad CRC");
    frame[4..frame.len() - 2].iter().map(|b| format!("{b:02X}")).collect()
}

#[tokio::test]
async fn rfid_client_mode_pushes_triggered_tag() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let engine = Engine::new(tokio::runtime::Handle::current());
    let id = engine.add(preset_with("rfid-uhf-tcp-client", |p| {
        p.transport = periphsim_core::Transport::TcpClient { connect: addr, reconnect_ms: 100 };
    }));
    engine.start(id).unwrap();
    let (mut sock, _) = timeout(Duration::from_secs(3), listener.accept()).await.unwrap().unwrap();
    wait_state(&engine, id, LinkState::Ready).await;

    let fields = HashMap::from([("epc".to_string(), "E2000017221101441890ABCD".to_string())]);
    engine.trigger(id, Trigger { frame: None, fields, count: 2 }).unwrap();
    let mut buf = [0u8; 36];
    timeout(Duration::from_secs(3), sock.read_exact(&mut buf)).await.unwrap().unwrap();
    assert_eq!(parse_uhf(&buf[..18]), "E2000017221101441890ABCD");
    assert_eq!(parse_uhf(&buf[18..]), "E2000017221101441890ABCD");
    assert_eq!(engine.status(id).unwrap().frames_sent, 2);
}

#[tokio::test]
async fn tcp_server_answers_reply_rule() {
    let port = free_port();
    let engine = Engine::new(tokio::runtime::Handle::current());
    let id = engine.add(preset_with("scale-on-request", |p| {
        p.transport = periphsim_core::Transport::TcpServer { bind: format!("127.0.0.1:{port}"), max_clients: None };
        p.reply[0].delay_ms = 0;
    }));
    engine.set_override(id, "weight", Some("12.5".into()));
    engine.start(id).unwrap();
    wait_listening(&engine, id).await;
    let mut sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    // Two requests in one packet, split across a boundary: both must be answered.
    sock.write_all(b"Q\r\nZ").await.unwrap();
    sock.write_all(b"\r\n").await.unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 64];
    while got.len() < b"ST,NT,+00012.5kg\r\nOK\r\n".len() {
        let n = timeout(Duration::from_secs(3), sock.read(&mut buf)).await.unwrap().unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8(got).unwrap();
    assert!(text.ends_with("NT,+00012.5kg\r\nOK\r\n"), "{text:?}");
}

#[tokio::test]
async fn interval_streaming_and_drop_fault() {
    let port = free_port();
    let engine = Engine::new(tokio::runtime::Handle::current());
    let id = engine.add(preset_with("barcode-tcp", |p| {
        p.transport = periphsim_core::Transport::TcpServer { bind: format!("127.0.0.1:{port}"), max_clients: None };
        p.send.mode = periphsim_core::profile::SendMode::Interval;
        p.send.interval_ms = 20;
    }));
    engine.start(id).unwrap();
    wait_listening(&engine, id).await;
    let mut sock = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut buf = [0u8; 15];
    timeout(Duration::from_secs(3), sock.read_exact(&mut buf)).await.unwrap().unwrap();
    let code = std::str::from_utf8(&buf[..13]).unwrap();
    assert!(code.starts_with("899") && code.chars().all(|c| c.is_ascii_digit()), "{code}");
    assert_eq!(&buf[13..], b"\r\n");

    engine.set_faults(id, Faults { drop: 1.0, ..Default::default() });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut drain = [0u8; 4096];
    let _ = timeout(Duration::from_millis(50), sock.read(&mut drain)).await;
    let before = engine.status(id).unwrap().dropped;
    let r = timeout(Duration::from_millis(200), sock.read(&mut drain)).await;
    assert!(r.is_err(), "nothing should arrive while every frame is dropped");
    assert!(engine.status(id).unwrap().dropped > before);
}

#[tokio::test]
async fn control_api_triggers_device() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let engine = Engine::new(tokio::runtime::Handle::current());
    let id = engine.add(preset_with("rfid-uhf-tcp-client", |p| {
        p.transport = periphsim_core::Transport::TcpClient { connect: addr, reconnect_ms: 100 };
    }));
    let api = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_addr = api.local_addr().unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    tokio::spawn(periphsim_engine::api::serve(engine.clone(), api, stop.clone()));

    let http = |method: &str, path: &str, body: &str| {
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        async move {
            let mut s = TcpStream::connect(api_addr).await.unwrap();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            out
        }
    };
    assert!(http("POST", "/devices/rfid-reader-client/start", "").await.starts_with("HTTP/1.1 204"));
    let (mut sock, _) = timeout(Duration::from_secs(3), listener.accept()).await.unwrap().unwrap();
    wait_state(&engine, id, LinkState::Ready).await;
    let resp =
        http("POST", "/devices/rfid-reader-client/trigger", r#"{"fields":{"epc":"E28068940000501234567890"}}"#).await;
    assert!(resp.starts_with("HTTP/1.1 202"), "{resp}");
    let mut buf = [0u8; 18];
    timeout(Duration::from_secs(3), sock.read_exact(&mut buf)).await.unwrap().unwrap();
    assert_eq!(parse_uhf(&buf), "E28068940000501234567890");

    let resp = http("POST", "/devices/rfid-reader-client/trigger", r#"{"fields":{"nope":"1"}}"#).await;
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
    let resp = http("GET", "/devices", "").await;
    assert!(resp.contains("\"state\":\"ready\"") && resp.contains("\"frames_sent\":1"), "{resp}");
    stop.cancel();
}

#[cfg(unix)]
#[tokio::test]
async fn modbus_over_virtual_serial_port() {
    let engine = Engine::new(tokio::runtime::Handle::current());
    let id = engine.add(preset_with("modbus-rtu-sensor", |p| p.reply[0].delay_ms = 0));
    engine.set_override(id, "temp", Some("253".into()));
    engine.start(id).unwrap();
    wait_state(&engine, id, LinkState::Ready).await;
    let path = engine.status(id).unwrap().peers[0].clone();

    let reply = tokio::task::spawn_blocking(move || {
        use std::io::{Read, Write};
        let mut port = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
        port.write_all(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B]).unwrap();
        let mut buf = [0u8; 9];
        port.read_exact(&mut buf).unwrap();
        buf
    });
    let buf = timeout(Duration::from_secs(3), reply).await.unwrap().unwrap();
    assert_eq!(&buf[..5], &[0x01, 0x03, 0x04, 0x00, 0xFD]); // 253 = 0x00FD
    let crc = Algo::Crc16Modbus.compute(&buf[..7]);
    assert_eq!(buf[7..], [(crc & 0xFF) as u8, (crc >> 8) as u8]);
}

/// Removes Telnet commands from what an RFC 2217 server sent and undoes the 0xFF escaping.
fn telnet_data(raw: &[u8]) -> Vec<u8> {
    let (mut out, mut i) = (vec![], 0);
    while i < raw.len() {
        match (raw[i], raw.get(i + 1).copied()) {
            (0xFF, Some(0xFF)) => {
                out.push(0xFF);
                i += 2;
            }
            (0xFF, Some(250)) => {
                // IAC SB ... IAC SE
                while !(raw[i] == 0xFF && raw.get(i + 1) == Some(&240)) {
                    i += 1;
                }
                i += 2;
            }
            (0xFF, Some(_)) => i += 3,
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// Works on every OS: no virtual port driver, the application connects over TCP.
#[tokio::test]
async fn modbus_over_rfc2217_network_serial_port() {
    let port = free_port();
    let engine = Engine::new(tokio::runtime::Handle::current());
    let id = engine.add(preset_with("modbus-rtu-sensor", |p| {
        p.reply[0].delay_ms = 0;
        if let periphsim_core::Transport::Serial { port: name, .. } = &mut p.transport {
            *name = format!("rfc2217:127.0.0.1:{port}");
        }
    }));
    // 255 = 0x00FF: the 0xFF byte must be doubled on the wire and arrive once.
    engine.set_override(id, "temp", Some("255".into()));
    engine.start(id).unwrap();
    let url = format!("rfc2217://127.0.0.1:{port}");
    for _ in 0..200 {
        if engine.status(id).unwrap().detail.contains(&url) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(engine.status(id).unwrap().detail.contains(&url), "{:?}", engine.status(id));

    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    // Agree to COM-PORT-OPTION, then set 9600 baud the way serial libraries do.
    let mut hello = vec![0xFF, 251, 44, 0xFF, 250, 44, 1];
    hello.extend_from_slice(&9600u32.to_be_bytes());
    hello.extend_from_slice(&[0xFF, 240]);
    s.write_all(&hello).await.unwrap();
    s.write_all(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B]).await.unwrap();

    let mut raw = vec![];
    let mut buf = [0u8; 256];
    let data = timeout(Duration::from_secs(3), async {
        loop {
            let n = s.read(&mut buf).await.unwrap();
            assert!(n > 0, "server closed");
            raw.extend_from_slice(&buf[..n]);
            let d = telnet_data(&raw);
            if d.len() >= 9 {
                return d;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(&data[..5], &[0x01, 0x03, 0x04, 0x00, 0xFF]);
    let crc = Algo::Crc16Modbus.compute(&data[..7]);
    assert_eq!(data[7..9], [(crc & 0xFF) as u8, (crc >> 8) as u8]);
    // The baud rate was acknowledged (SERVER_SET_BAUDRATE = 101).
    assert!(raw.windows(3).any(|w| w == [250, 44, 101]));
    engine.stop_all();
}
