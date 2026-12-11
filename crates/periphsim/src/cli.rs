//! Headless commands.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, bail};
use periphsim_core::matcher::{to_ascii, to_hex};
use periphsim_core::session::{self, LoadedDevice};
use periphsim_core::{Renderer, presets};
use periphsim_engine::{Dir, Engine, Event};
use tokio::sync::broadcast::error::RecvError;

/// Loads files and `preset:<id>` arguments.
pub fn load(args: &[String]) -> anyhow::Result<Vec<LoadedDevice>> {
    let mut out = Vec::new();
    for a in args {
        if let Some(id) = a.strip_prefix("preset:") {
            let p = presets::get(id).with_context(|| format!("no preset `{id}` (see `periphsim presets`)"))?;
            out.push(LoadedDevice { text: p.toml.to_string(), profile: p.profile(), autostart: true, path: None });
        } else {
            out.extend(session::load(Path::new(a)).map_err(|e| anyhow::anyhow!(e))?);
        }
    }
    Ok(out)
}

pub fn check(files: Vec<String>) -> anyhow::Result<()> {
    for dev in load(&files)? {
        let p = &dev.profile;
        println!("✓ {}  ({})", p.name, p.transport.summary());
        let mut r = Renderer::new(p).map_err(|e| anyhow::anyhow!(e))?;
        for frame in p.frames.keys() {
            let (bytes, _) =
                r.render(frame, &HashMap::new(), &HashMap::new()).map_err(|e| anyhow::anyhow!("{frame}: {e}"))?;
            println!("    {frame:<10} {:>3} B  {}", bytes.len(), to_ascii(&bytes));
            println!("    {:<10}        {}", "", to_hex(&bytes));
        }
    }
    Ok(())
}

pub fn presets(id: Option<String>) -> anyhow::Result<()> {
    match id {
        Some(id) => {
            let p = presets::get(&id).with_context(|| format!("no preset `{id}`"))?;
            print!("{}", p.toml);
        }
        None => {
            for p in presets::ALL {
                println!("{:<22} {}", p.id, p.title());
            }
            println!("\nRun one: periphsim run preset:<id>   Copy one: periphsim presets <id> > my-device.toml");
        }
    }
    Ok(())
}

pub fn ports() -> anyhow::Result<()> {
    let ports = periphsim_engine::serial_ports();
    if ports.is_empty() {
        println!("no serial ports found");
    }
    for p in ports {
        println!("{p}");
    }
    Ok(())
}

pub fn run(files: Vec<String>, api: Option<String>, hex: bool, quiet: bool) -> anyhow::Result<()> {
    let devices = load(&files)?;
    if devices.is_empty() {
        bail!("nothing to run");
    }
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        let engine = Engine::new(tokio::runtime::Handle::current());
        let mut events = engine.subscribe();
        let mut names = HashMap::new();
        for d in devices {
            let id = engine.add(d.profile);
            names.insert(id, engine.profile(id).map(|p| p.name).unwrap_or_default());
            engine.start(id).map_err(|e| anyhow::anyhow!(e))?;
        }
        let stop = tokio_util::sync::CancellationToken::new();
        if let Some(addr) = api {
            let listener = tokio::net::TcpListener::bind(&addr).await.with_context(|| format!("control API on {addr}"))?;
            println!("control API on http://{}/devices", listener.local_addr()?);
            tokio::spawn(periphsim_engine::api::serve(engine.clone(), listener, stop.clone()));
        }
        let mut last_detail: HashMap<u64, String> = HashMap::new();
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break,
                _ = terminate() => break,
                _ = tick.tick() => {
                    for id in engine.ids() {
                        let Some(st) = engine.status(id) else { continue };
                        if last_detail.get(&id) != Some(&st.detail) {
                            println!("{} [{}] {}", now(), name(&engine, &names, id), st.detail);
                            last_detail.insert(id, st.detail);
                        }
                    }
                }
                ev = events.recv() => match ev {
                    Ok(Event::Traffic { device, dir, peer, bytes, at }) if !quiet => {
                        let arrow = if dir == Dir::Out { "->" } else { "<-" };
                        let data = if hex { to_hex(&bytes) } else { to_ascii(&bytes) };
                        println!("{} [{}] {arrow} {peer}  {data}", at.format("%H:%M:%S%.3f"), name(&engine, &names, device));
                    }
                    Ok(Event::Log { device, error, message, at }) if error || !quiet => {
                        let tag = if error { "error: " } else { "" };
                        println!("{} [{}] {tag}{message}", at.format("%H:%M:%S%.3f"), name(&engine, &names, device));
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
        stop.cancel();
        engine.stop_all();
        tokio::time::sleep(Duration::from_millis(100)).await;
        anyhow::Ok(())
    })
}

fn name(engine: &Engine, cache: &HashMap<u64, String>, id: u64) -> String {
    engine.profile(id).map(|p| p.name).or_else(|| cache.get(&id).cloned()).unwrap_or_else(|| id.to_string())
}

fn now() -> String {
    chrono::Local::now().format("%H:%M:%S%.3f").to_string()
}

#[cfg(unix)]
async fn terminate() {
    match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(mut s) => {
            s.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

#[cfg(not(unix))]
async fn terminate() {
    std::future::pending::<()>().await
}
