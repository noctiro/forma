//! One Leptos tree and one serialized command stream for both preview modes.
mod audio;
mod backend;
mod canvas;
mod cursor;
mod data;
mod form;
mod inspector;
mod post;
mod runtime;
mod workbench;
mod world;

use self::{
    backend::Backend,
    data::{Info, Snapshot},
    runtime::{Command, Ui},
};
use crate::{PreviewApp, PreviewSession, protocol::Request};
use base64::prelude::{BASE64_STANDARD, Engine as _};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

#[cfg(feature = "server")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start_live() {
    release_module();
    mount(backend::Live::new());
}

// Once instantiated, the page no longer needs a second copy of the module.
fn release_module() {
    if let Some(script) = document().get_element_by_id("wasm") {
        script.remove();
    }
}

/// Called by the project's WASM entry point. Headless consumers create their
/// own sessions with the exported constructor and have no browser document.
pub fn mount_offline<A: PreviewApp>(
    create: impl FnOnce(&[u8]) -> Result<PreviewSession<A>, String>,
) {
    let Some(doc) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(resources) = doc.get_element_by_id("resources") else {
        return;
    };
    release_module();
    resources.remove();
    let session = BASE64_STANDARD
        .decode(resources.text_content().unwrap_or_default())
        .map_err(|error| error.to_string())
        .and_then(|bytes| create(&bytes));
    match session {
        Ok(session) => mount(backend::Offline {
            session,
            buffer: Vec::new(),
        }),
        Err(message) => show_error(message),
    }
}

fn show_error(message: String) {
    leptos::mount::mount_to_body(move || {
        view! {
            <p role="alert">"Could not load Forma Preview. "{message}</p>
        }
    });
}

fn mount<B: Backend>(mut backend: B) {
    spawn_local(async move {
        match bootstrap(&mut backend).await {
            Ok((info, snapshot)) => {
                leptos::mount::mount_to_body(move || {
                    let (send, receive) = futures_channel::mpsc::channel(32);
                    let ui = Ui::new(info, snapshot, send);
                    runtime::observe(ui, backend.client());
                    spawn_local(runtime::run(backend, ui, receive));
                    view! { <workbench::Workbench ui=ui live=B::LIVE/> }
                });
            }
            Err(message) => show_error(message),
        }
    });
}

async fn bootstrap(backend: &mut impl Backend) -> Result<(Info, Snapshot), String> {
    let info = backend.info().await?;
    let entry =
        preference("entry").and_then(|id| info.entries.iter().position(|entry| entry.id == id));
    let reduced = preference("motion").map_or_else(system_motion, |value| value == "1");
    let mut initial = Some(backend::Initial { entry, reduced });
    // No snapshot exists yet, so the workbench cannot show its normal retry
    // action. Keep this backend and its initialization inputs intact.
    loop {
        let message = match backend
            .render(initial.take())
            .await
            .and_then(|json| parse(&json))
        {
            Ok(snapshot) => return Ok((info, snapshot)),
            Err(message) => message,
        };
        let body = document().body().ok_or("missing preview document")?;
        let (retry, wait) = futures_channel::oneshot::channel();
        let _prompt = leptos::mount::mount_to(body, move || {
            let retry = StoredValue::new(Some(retry));
            view! {
                <div>
                    <p role="alert">{message}</p>
                    <button id="retry" on:click=move |_| {
                        if let Some(retry) = retry.write_value().take() {
                            let _ = retry.send(());
                        }
                    }>"Retry render"</button>
                </div>
            }
        });
        wait.await.map_err(|_| "preview closed")?;
    }
}

fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|e| e.to_string())
}

fn element<T: JsCast>(id: &str) -> Option<T> {
    document().get_element_by_id(id)?.dyn_into().ok()
}

fn system_motion() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|q| q.matches())
}

fn storage(key: &str) -> Option<(web_sys::Storage, String)> {
    if matches!(key, "scheme" | "contrast") {
        Some((window().local_storage().ok()??, format!("forma:{key}")))
    } else {
        Some((
            window().session_storage().ok()??,
            format!("forma-preview:{key}"),
        ))
    }
}

fn preference(key: &str) -> Option<String> {
    let (storage, name) = storage(key)?;
    storage.get_item(&name).ok().flatten()
}

fn save(key: &str, value: &str) {
    if let Some((storage, name)) = storage(key) {
        let _ = storage.set_item(&name, value);
    }
}
