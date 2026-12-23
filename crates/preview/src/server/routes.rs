//! Decode the request once. Only session operations cross the worker queue.
use super::http::{Request, Response};
use crate::{PreviewRasterOptions, protocol::InputRequest, session::PixelRequest};
use forma_model::Rect;
use forma_runtime::{ConnectionId, MountId, WindowId};
use std::sync::Arc;

pub(super) enum Route {
    Index,
    Module,
    Favicon,
    Events(u64),
    Session(Operation),
}

pub(super) enum Operation {
    Info,
    Render {
        client: u64,
        entry: Option<usize>,
        motion: Option<bool>,
    },
    Pixels {
        panel: Option<usize>,
        peer: bool,
        client: u64,
        viewport: crate::PreviewViewport,
        options: PreviewRasterOptions,
        visual_revision: u64,
        region: Rect,
    },
    Export {
        id: String,
        window: WindowId,
        revision: u64,
    },
    Input(InputRequest),
}

pub(super) fn parse(request: &Request, module_path: &str) -> Result<Route, Response> {
    let mut parts = request.line()?.split_whitespace();
    let bad = |msg: &str| Response::err("400 Bad Request", msg);
    let method = parts.next().ok_or_else(|| bad("missing method"))?;
    let target = parts.next().ok_or_else(|| bad("missing target"))?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let param = |name: &str| {
        form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    };
    let number = |key| {
        param(key)
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| bad("missing or invalid revision or window"))
    };
    let flag = |key| match param(key).as_deref() {
        Some("1") => Ok(Some(true)),
        Some("0") => Ok(Some(false)),
        None => Ok(None),
        _ => Err(bad("invalid boolean option")),
    };
    let client = param("client")
        .map(|v| v.parse())
        .transpose()
        .map_err(|_| bad("invalid client"))?
        .unwrap_or(0);
    let operation = match (method, path) {
        ("GET", "/") => return Ok(Route::Index),
        ("GET", path) if path == module_path => return Ok(Route::Module),
        ("GET", "/favicon.ico") => return Ok(Route::Favicon),
        ("GET", "/api/events") => return Ok(Route::Events(client)),
        ("GET", "/api/info") => Operation::Info,
        ("POST", "/api/render") => Operation::Render {
            client,
            entry: param("entry")
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| bad("invalid entry"))?,
            motion: flag("motion")?,
        },
        ("POST", "/api/input") => Operation::Input(
            serde_json::from_slice(request.body()).map_err(|e| bad(&e.to_string()))?,
        ),
        ("GET", "/api/pixels") => {
            let coordinate = |key| {
                param(key)
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|&n| {
                        (0..=i32::MAX - 65535).contains(&n)
                            && (matches!(key, "x" | "y") || n <= 65535)
                    })
                    .ok_or_else(|| bad("missing or invalid pixel coordinates"))
            };
            Operation::Pixels {
                panel: param("panel")
                    .map(|v| v.parse())
                    .transpose()
                    .map_err(|_| bad("invalid panel"))?,
                peer: flag("peer")?.unwrap_or(false),
                client,
                visual_revision: number("visualRevision")?,
                region: Rect::new(
                    coordinate("x")?,
                    coordinate("y")?,
                    coordinate("w")?,
                    coordinate("h")?,
                ),
                viewport: crate::PreviewViewport::parse(
                    &param("viewport").unwrap_or_else(|| "16:9".into()),
                )
                .ok_or_else(|| bad("invalid viewport"))?,
                options: PreviewRasterOptions {
                    carrier_grid: flag("grid")?.unwrap_or(false),
                    world_alpha_cutoff: flag("cutoff")?.unwrap_or(true),
                },
            }
        }
        ("GET", "/api/export") => Operation::Export {
            id: param("id")
                .ok_or_else(|| bad("missing export id"))?
                .into_owned(),
            window: WindowId {
                connection: ConnectionId(number("connection")?),
                mount: MountId(number("mount")?),
            },
            revision: number("visualRevision")?,
        },
        _ => return Err(Response::err("404 Not Found", "unknown route")),
    };
    Ok(Route::Session(operation))
}

pub(super) enum Reply {
    Ready(Response),
    Snapshot(Arc<String>),
    Pixels(PixelRequest),
}
