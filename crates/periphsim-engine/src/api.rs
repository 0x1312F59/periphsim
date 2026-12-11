//! Local HTTP control API, so automated tests can drive simulated devices.
//!
//! ```text
//! GET  /devices                          list devices with status
//! GET  /devices/{dev}                    one device
//! POST /devices/{dev}/start | /stop | /disconnect
//! POST /devices/{dev}/trigger            {"frame": "tag", "fields": {"epc": "E200..."}, "count": 1}
//! POST /devices/{dev}/send               {"hex": "02 41 03"} or {"text": "OK\r\n"}
//! PUT  /devices/{dev}/overrides          {"weight": "12.5", "status": null}
//! PUT  /devices/{dev}/faults             {"drop": 0.1, "split": 3}
//! ```
//! `{dev}` is the device id, its exact name, or its slug.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use periphsim_core::Faults;
use periphsim_core::matcher::parse_hex;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::{DeviceId, DeviceStatus, Engine, Trigger, slug};

pub fn router(engine: Engine) -> Router {
    Router::new()
        .route("/devices", get(list))
        .route("/devices/{dev}", get(one))
        .route("/devices/{dev}/start", post(start))
        .route("/devices/{dev}/stop", post(stop))
        .route("/devices/{dev}/disconnect", post(disconnect))
        .route("/devices/{dev}/trigger", post(trigger))
        .route("/devices/{dev}/send", post(send))
        .route("/devices/{dev}/overrides", put(overrides))
        .route("/devices/{dev}/faults", put(faults))
        .with_state(engine)
}

/// Serves until `shutdown` is cancelled. Bind first so address errors surface to the caller.
pub async fn serve(engine: Engine, listener: TcpListener, shutdown: CancellationToken) -> std::io::Result<()> {
    axum::serve(listener, router(engine)).with_graceful_shutdown(async move { shutdown.cancelled().await }).await
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

fn conflict(msg: String) -> ApiError {
    ApiError(StatusCode::CONFLICT, msg)
}

fn find(engine: &Engine, key: &str) -> ApiResult<DeviceId> {
    engine.find(key).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("no device `{key}`")))
}

#[derive(Serialize)]
struct DeviceView {
    id: DeviceId,
    name: String,
    slug: String,
    transport: String,
    running: bool,
    frames: Vec<String>,
    fields: Vec<String>,
    overrides: HashMap<String, String>,
    faults: Faults,
    #[serde(flatten)]
    status: DeviceStatus,
}

fn view(engine: &Engine, id: DeviceId) -> Option<DeviceView> {
    let p = engine.profile(id)?;
    Some(DeviceView {
        id,
        slug: slug(&p.name),
        transport: p.transport.summary(),
        running: engine.is_running(id),
        frames: p.frames.keys().cloned().collect(),
        fields: p.fields.keys().cloned().collect(),
        overrides: engine.overrides(id),
        faults: engine.faults(id),
        status: engine.status(id).unwrap_or_default(),
        name: p.name,
    })
}

async fn list(State(engine): State<Engine>) -> Json<Vec<DeviceView>> {
    Json(engine.ids().into_iter().filter_map(|id| view(&engine, id)).collect())
}

async fn one(State(engine): State<Engine>, Path(dev): Path<String>) -> ApiResult<Json<DeviceView>> {
    let id = find(&engine, &dev)?;
    view(&engine, id).map(Json).ok_or_else(|| bad("gone"))
}

async fn start(State(engine): State<Engine>, Path(dev): Path<String>) -> ApiResult<StatusCode> {
    let id = find(&engine, &dev)?;
    engine.start(id).map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stop(State(engine): State<Engine>, Path(dev): Path<String>) -> ApiResult<StatusCode> {
    let id = find(&engine, &dev)?;
    engine.stop(id);
    Ok(StatusCode::NO_CONTENT)
}

async fn disconnect(State(engine): State<Engine>, Path(dev): Path<String>) -> ApiResult<StatusCode> {
    let id = find(&engine, &dev)?;
    engine.disconnect(id).map_err(conflict)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct TriggerBody {
    frame: Option<String>,
    #[serde(default)]
    fields: HashMap<String, serde_json::Value>,
    count: Option<u32>,
}

fn json_to_string(v: serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    }
}

async fn trigger(
    State(engine): State<Engine>,
    Path(dev): Path<String>,
    body: Option<Json<TriggerBody>>,
) -> ApiResult<StatusCode> {
    let id = find(&engine, &dev)?;
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let count = body.count.unwrap_or(1);
    if count == 0 || count > 10_000 {
        return Err(bad("count must be 1..=10000"));
    }
    if let Some(p) = engine.profile(id)
        && let Some(k) = body.fields.keys().find(|k| !p.fields.contains_key(*k))
    {
        return Err(bad(format!("unknown field `{k}`")));
    }
    let fields = body.fields.into_iter().map(|(k, v)| (k, json_to_string(v))).collect();
    engine.trigger(id, Trigger { frame: body.frame, fields, count }).map_err(conflict)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendBody {
    hex: Option<String>,
    text: Option<String>,
}

async fn send(
    State(engine): State<Engine>,
    Path(dev): Path<String>,
    Json(body): Json<SendBody>,
) -> ApiResult<StatusCode> {
    let id = find(&engine, &dev)?;
    let bytes = match (body.hex, body.text) {
        (Some(h), None) => parse_hex(&h).map_err(|e| bad(e.to_string()))?,
        (None, Some(t)) => t.into_bytes(),
        _ => return Err(bad("give exactly one of `hex` or `text`")),
    };
    engine.send_raw(id, bytes).map_err(conflict)?;
    Ok(StatusCode::ACCEPTED)
}

async fn overrides(
    State(engine): State<Engine>,
    Path(dev): Path<String>,
    Json(body): Json<HashMap<String, serde_json::Value>>,
) -> ApiResult<Json<HashMap<String, String>>> {
    let id = find(&engine, &dev)?;
    let p = engine.profile(id).ok_or_else(|| bad("gone"))?;
    if let Some(k) = body.keys().find(|k| !p.fields.contains_key(*k)) {
        return Err(bad(format!("unknown field `{k}`")));
    }
    for (k, v) in body {
        let v = if v.is_null() { None } else { Some(json_to_string(v)) };
        engine.set_override(id, &k, v);
    }
    Ok(Json(engine.overrides(id)))
}

async fn faults(
    State(engine): State<Engine>,
    Path(dev): Path<String>,
    Json(f): Json<Faults>,
) -> ApiResult<Json<Faults>> {
    let id = find(&engine, &dev)?;
    for (name, p) in [("drop", f.drop), ("corrupt", f.corrupt), ("garbage", f.garbage)] {
        if !(0.0..=1.0).contains(&p) {
            return Err(bad(format!("{name} must be between 0 and 1")));
        }
    }
    engine.set_faults(id, f);
    Ok(Json(engine.faults(id)))
}
