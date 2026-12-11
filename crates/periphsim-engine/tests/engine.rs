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
    assert!(http("POST", "/devices/rfid-reader-client-mode/start", "").await.starts_with("HTTP/1.1 204"));
    let (mut sock, _) = timeout(Duration::from_secs(3), listener.accept()).await.unwrap().unwrap();
    wait_state(&engine, id, LinkState::Ready).await;
    let resp =
        http("POST", "/devices/rfid-reader-client-mode/trigger", r#"{"fields":{"epc":"E28068940000501234567890"}}"#)
            .await;
    assert!(resp.starts_with("HTTP/1.1 202"), "{resp}");
    let mut buf = [0u8; 18];
    timeout(Duration::from_secs(3), sock.read_exact(&mut buf)).await.unwrap().unwrap();
    assert_eq!(parse_uhf(&buf), "E28068940000501234567890");

    let resp = http("POST", "/devices/rfid-reader-client-mode/trigger", r#"{"fields":{"nope":"1"}}"#).await;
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
