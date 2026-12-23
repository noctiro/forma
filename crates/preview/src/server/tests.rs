//! Exercise the same HTTP handling path as TCP clients without requiring a listener.

use super::*;
use crate::Workbench;
use forma_model::{DENSITY, Node};
use serde_json::json;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn test_page() -> LivePage {
    LivePage::new(b"\0asm".to_vec(), "")
}

async fn exchange(
    session: &Server,
    request: &str,
) -> Result<(String, Vec<u8>), Box<dyn std::error::Error>> {
    // Small buffers force both endpoints to handle partial reads and writes.
    let (mut client, server) = tokio::io::duplex(127);
    let mut bytes = Vec::new();
    let roundtrip = async {
        client.write_all(request.as_bytes()).await?;
        client.shutdown().await?;
        client.read_to_end(&mut bytes).await?;
        io::Result::Ok(())
    };
    tokio::try_join!(roundtrip, http::respond(server, session, 42))?;
    let end = bytes
        .windows(4)
        .position(|chunk| chunk == b"\r\n\r\n")
        .ok_or("missing HTTP header boundary")?;
    let body = bytes.split_off(end + 4);
    Ok((String::from_utf8(bytes)?, body))
}

async fn send_input(
    session: &Server,
    event: &serde_json::Value,
) -> Result<(String, Vec<u8>), Box<dyn std::error::Error>> {
    send_input_as(session, 1, event).await
}

async fn send_input_as(
    session: &Server,
    client: u64,
    event: &serde_json::Value,
) -> Result<(String, Vec<u8>), Box<dyn std::error::Error>> {
    let body = json!({"client":client,"connection":1,"mount":1,"request":event}).to_string();
    let request = format!(
        "POST /api/input HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    exchange(session, &request).await
}

#[tokio::test]
async fn only_the_owner_can_release_a_press_across_a_peer_update()
-> Result<(), Box<dyn std::error::Error>> {
    let session = Workbench::new("Gestures")
        .screen(
            "canvas",
            "Canvas",
            |_| Node::new("target").size(40, 40).on_click(()),
            |_, ()| Ok(()),
        )
        .into_session()?;
    let (server, _worker) = Server::start(session, test_page());
    let (_, first) = exchange(&server, "POST /api/render HTTP/1.1\r\n\r\n").await?;
    let initial: serde_json::Value = serde_json::from_slice(&first)?;
    let generation = &initial["generation"];
    let down = json!({"kind":"pressed", "generation":generation, "index":0});
    let release = json!({"kind":"pressed", "generation":generation, "index":null});
    assert!(
        send_input(&server, &down)
            .await?
            .0
            .starts_with("HTTP/1.1 2")
    );
    let action = json!({"kind":"dispatch", "generation":generation, "index":0});
    let (_, bytes) = send_input_as(&server, 2, &action).await?;
    let changed: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_ne!(&changed["generation"], generation);
    let peer_down = json!({"kind":"pressed", "generation":changed["generation"], "index":0});
    for event in [&release, &peer_down] {
        assert!(
            send_input_as(&server, 2, event)
                .await?
                .0
                .starts_with("HTTP/1.1 409")
        );
    }
    assert!(
        send_input(&server, &release)
            .await?
            .0
            .starts_with("HTTP/1.1 2")
    );
    assert!(
        send_input(&server, &down)
            .await?
            .0
            .starts_with("HTTP/1.1 409")
    );
    assert!(
        send_input_as(&server, 2, &peer_down)
            .await?
            .0
            .starts_with("HTTP/1.1 2")
    );
    // A rejected drag start can leave samples pending behind it in the same tab.
    for phase in ["Start", "Move", "End", "Cancel"] {
        let event = json!({
            "kind":"drag", "generation":generation, "index":0,
            "start":[5,5], "end":[6,6], "phase":phase,
        });
        assert!(
            send_input_as(&server, 2, &event)
                .await?
                .0
                .starts_with("HTTP/1.1 409")
        );
    }
    Ok(())
}

#[tokio::test]
async fn workbench_routes_share_rendered_state_and_encode_world_pixels() {
    let app = Workbench::new("Preview").world(
        "board",
        "Board",
        |_| {
            forma_runtime::world::panel_with(
                forma_model::View::from_node(
                    Node::stack("board")
                        .child(Node::new("tile").at(20, 30).size(60, 24).bg_rgb(0x203040)),
                ),
                forma_runtime::world::PanelOptions::new().resolution([120, 80]),
            )
        },
        |_, (): ()| Ok(()),
    );
    let session = app.into_session().unwrap();
    let local_info = session.describe::<String>();
    let (session, _worker) = Server::start(session, test_page());
    let request = async |method: &str, target: &str| {
        let raw =
            format!("{method} {target} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n");
        exchange(&session, &raw).await.unwrap()
    };
    let (headers, html) = request("GET", "/").await;
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    assert_eq!(html, session.page.html.as_bytes());
    assert!(headers.contains("Cache-Control: no-store"));
    let (headers, module) = request("GET", &session.page.module_path).await;
    assert_eq!(module, session.page.module);
    assert!(headers.contains("Cache-Control: private, max-age=31536000, immutable"));
    for (method, path) in [
        ("GET", "/workbench-stale.wasm"),
        ("POST", session.page.module_path.as_str()),
    ] {
        let (headers, _) = request(method, path).await;
        assert!(headers.starts_with("HTTP/1.1 404 Not Found"));
        assert!(headers.contains("Cache-Control: no-store"));
    }
    let (headers, body) = request("GET", "/favicon.ico").await;
    assert!(headers.starts_with("HTTP/1.1 204 No Content"));
    assert!(body.is_empty());
    let (headers, info) = request("GET", "/api/info").await;
    assert!(headers.contains("Cache-Control: no-store"));
    let remote_info: crate::session::SessionInfo<String> = serde_json::from_slice(&info).unwrap();
    assert_eq!(remote_info.title, local_info.title);
    assert_eq!(remote_info.entries, local_info.entries);
    for (raw, status) in [
        (
            "POST /api/input HTTP/1.1\r\nContent-Length: 8\r\n\r\n{}",
            "400 Bad Request",
        ),
        ("GET /missing HTTP/1.1\r\n\r\n", "404 Not Found"),
    ] {
        let (headers, body) = exchange(&session, raw).await.unwrap();
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {status}")),
            "{headers}"
        );
        assert!(serde_json::from_slice::<serde_json::Value>(&body).is_ok());
    }
    let region = "/api/pixels?x=0&y=0&w=120&h=80";
    let (headers, _) = request("GET", &format!("{region}&visualRevision=0")).await;
    assert!(headers.starts_with("HTTP/1.1 409 Conflict"));
    let (headers, scene) = request("POST", "/api/render").await;
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    let scene: serde_json::Value = serde_json::from_slice(&scene).unwrap();
    assert_eq!(scene["presentation"], "WorldPanel");
    let revision = scene["visualRevision"].as_u64().unwrap();
    for (value, status) in [
        ("invalid".to_owned(), "400 Bad Request"),
        ((revision + 1).to_string(), "409 Conflict"),
    ] {
        let (headers, _) = request("GET", &format!("{region}&visualRevision={value}")).await;
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {status}")),
            "{headers}"
        );
    }
    let (headers, pixels) = request("GET", &format!("{region}&visualRevision={revision}")).await;
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    assert!(headers.contains("Cache-Control: no-store"));
    assert_eq!(pixels.len(), 120 * 80 * usize::from(DENSITY).pow(2) * 4);
    assert!(pixels.as_chunks::<4>().0.iter().any(|rgba| rgba[3] != 0));
    assert!(headers.contains(&format!("Content-Length: {}\r\n", pixels.len())));
    let (_, escaped) = request(
        "GET",
        "/api/pixels?x=0&y=0&%77=12%30&h=80&w=1&visualRevision=1",
    )
    .await;
    assert_eq!(escaped, pixels);
    let (headers, body) = request("GET", "/api/events").await;
    assert!(headers.contains("text/event-stream"));
    assert_eq!(
        body,
        b"event: boot\ndata: 42\n\nevent: revision\ndata: 1\n\n"
    );
}

#[tokio::test]
async fn pointer_routes_require_an_explicit_shift_state_before_dispatch()
-> Result<(), Box<dyn std::error::Error>> {
    let app = Workbench::new("Preview").screen(
        "canvas",
        "Canvas",
        |_| {
            Node::new("target")
                .size(40, 40)
                .on_click(())
                .on_secondary(())
        },
        |_, ()| Ok(()),
    );
    let (session, _worker) = Server::start(app.into_session().unwrap(), test_page());
    for kind in ["press", "secondary"] {
        let (_, frame) = exchange(&session, "POST /api/render HTTP/1.1\r\n\r\n").await?;
        let state: serde_json::Value = serde_json::from_slice(&frame).unwrap();
        let mut event = json!({"kind":kind,"generation": state["generation"], "point":[5,5]});
        if kind == "press" {
            event["index"] = state["frame"]["semantics"][0]["target"]["index"].clone();
        }
        let (headers, _) = send_input(&session, &event).await?;
        assert!(headers.starts_with("HTTP/1.1 400 Bad Request"), "{headers}");
        event["shift"] = json!(kind == "secondary");
        let mut malformed = event.clone();
        malformed["unexpected"] = json!(true);
        assert!(
            send_input(&session, &malformed)
                .await?
                .0
                .starts_with("HTTP/1.1 400 Bad Request")
        );
        let (headers, body) = send_input(&session, &event).await?;
        assert!(headers.starts_with("HTTP/1.1 200 OK"), "{headers}");
        if kind == "secondary" {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["presentation"],
                "Screen"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn navigation_returns_the_new_focus_in_one_response() -> Result<(), Box<dyn std::error::Error>>
{
    let app = Workbench::new("Preview").screen(
        "canvas",
        "Canvas",
        |_| {
            Node::column("page")
                .child(Node::new("top").size(40, 20).on_click(()))
                .child(Node::new("bottom").size(40, 20).on_click(()))
        },
        |_, ()| Ok(()),
    );
    let (session, _worker) = Server::start(app.into_session().unwrap(), test_page());
    let (_, frame) = exchange(&session, "POST /api/render HTTP/1.1\r\n\r\n").await?;
    let state: serde_json::Value = serde_json::from_slice(&frame).unwrap();
    let generation = &state["generation"];
    assert_eq!(state["focused"], 0);
    for event in [
        json!({"kind":"shortcut", "generation":generation, "focus":0, "key":2}),
        json!({"kind":"navigate", "generation":generation, "focus":1, "key":2}),
    ] {
        let (headers, _) = send_input(&session, &event).await?;
        assert!(headers.starts_with("HTTP/1.1 400 Bad Request"), "{headers}");
    }
    let down = json!({"kind":"navigate", "generation":generation, "key":"Down"});
    let (headers, body) = send_input(&session, &down).await?;
    assert!(headers.starts_with("HTTP/1.1 200 OK"), "{headers}");
    let moved: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(moved["focused"], 1);
    let again = json!({"kind":"navigate", "generation":moved["generation"], "key":"Down"});
    assert!(
        send_input(&session, &again)
            .await?
            .0
            .starts_with("HTTP/1.1 204 No Content")
    );
    Ok(())
}

#[tokio::test]
async fn slow_transfers_have_separate_limits_and_return_capacity_on_disconnect() {
    use tokio::time::{Duration, timeout};
    let app = Workbench::new("Busy").hud("canvas", "Canvas", Default::default(), |_| {
        Node::new("root")
    });
    let (server, worker) = Server::start(app.into_session().unwrap(), test_page());
    let mut open = JoinSet::new();
    let mut sockets = Vec::new();
    let events = "GET /api/events HTTP/1.1\r\n\r\n";
    let pixels = "GET /api/pixels?x=0&y=0&w=40&h=40&visualRevision=1 HTTP/1.1\r\n\r\n";
    let render = "POST /api/render HTTP/1.1\r\n\r\n";
    exchange(&server, render).await.unwrap();
    timeout(Duration::from_secs(3), async {
        for (path, limit, permits) in [
            (events, MAX_EVENT_STREAMS, &server.events),
            (pixels, MAX_IMAGE_REQUESTS, &server.image_requests),
        ] {
            for _ in 0..limit {
                let (mut client, stream) = tokio::io::duplex(256);
                let shared = Arc::clone(&server);
                open.spawn(async move { http::respond(stream, &shared, 7).await });
                client.write_all(path.as_bytes()).await.unwrap();
                sockets.push(client);
            }
            while permits.available_permits() != 0 {
                tokio::task::yield_now().await;
            }
            let (status, body) = exchange(&server, path).await.unwrap();
            assert!(status.starts_with("HTTP/1.1 503 Service Unavailable"));
            assert!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["error"].is_string()
            );
        }
        // Requests enter the session queue before the captured frames acquire slots.
        while server.images.available_permits() != 0 {
            tokio::task::yield_now().await;
        }
        for path in [render, "GET / HTTP/1.1\r\n\r\n"] {
            let (status, _) = exchange(&server, path).await.unwrap();
            assert!(status.starts_with("HTTP/1.1 200 OK"));
        }
        drop(sockets);
        while let Some(result) = open.join_next().await {
            if let Err(error) = result.unwrap() {
                assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
            }
        }
        assert_eq!(server.events.available_permits(), MAX_EVENT_STREAMS);
        assert_eq!(
            server.image_requests.available_permits(),
            MAX_IMAGE_REQUESTS
        );
        assert_eq!(server.images.available_permits(), 2);
        for path in [events, pixels] {
            let (status, _) = exchange(&server, path).await.unwrap();
            assert!(status.starts_with("HTTP/1.1 200 OK"));
        }
        drop(server);
        worker.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn streamed_bands_keep_the_requested_frame_while_the_session_changes()
-> Result<(), Box<dyn std::error::Error>> {
    let mut session = Workbench::new("Bands")
        .hud("first", "First", Default::default(), |_| {
            Node::stack("root").children([
                Node::new("stripe")
                    .at(41, 12)
                    .size(99, 213)
                    .bg_rgb(0x5882ce),
                Node::new("tail").at(153, 180).size(32, 27).bg_rgb(0x951337),
            ])
        })
        .hud("second", "Second", Default::default(), |_| {
            Node::new("empty")
        })
        .into_session()?;
    session.render()?;
    // Include a clipped first row and a short final band.
    let expected = session.pixels(13, 21, 411, 205)?;
    assert!(expected.len() > 2 * 1024 * 1024);
    assert!(expected.iter().any(|&b| b != 0));
    let (server, worker) = Server::start(session, test_page());
    let (mut client, socket) = tokio::io::duplex(8192);
    let shared = Arc::clone(&server);
    let sending = tokio::spawn(async move { http::respond(socket, &shared, 42).await });
    client
        .write_all(b"GET /api/pixels?x=13&y=21&w=411&h=205&visualRevision=1 HTTP/1.1\r\n\r\n")
        .await?;
    let mut prefix = [0; 15];
    client.read_exact(&mut prefix).await?;
    assert_eq!(&prefix, b"HTTP/1.1 200 OK");
    let (headers, _) = send_input(&server, &json!({"kind":"open","index":1})).await?;
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    let (headers, _) = exchange(&server, "POST /api/render HTTP/1.1\r\n\r\n").await?;
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    let mut bytes = Vec::new();
    client.read_to_end(&mut bytes).await?;
    sending.await??;
    let split = bytes
        .windows(4)
        .position(|chunk| chunk == b"\r\n\r\n")
        .ok_or("missing header")?;
    assert!(
        std::str::from_utf8(&bytes[..split])?
            .contains(&format!("Content-Length: {}", expected.len()))
    );
    let body = &bytes[split + 4..];
    assert_eq!(body.len(), expected.len());
    assert!(body == expected);
    let (_, next) = exchange(
        &server,
        "GET /api/pixels?x=41&y=21&w=10&h=10&visualRevision=2 HTTP/1.1\r\n\r\n",
    )
    .await?;
    assert!(next.iter().all(|&byte| byte == 0));
    assert_eq!(server.images.available_permits(), 2);
    drop(server);
    worker.await?;
    Ok(())
}

#[tokio::test]
async fn cancelling_a_partial_pixel_transfer_releases_its_buffer_and_request_slot()
-> Result<(), Box<dyn std::error::Error>> {
    let mut session = Workbench::new("Cancel")
        .hud("canvas", "Canvas", Default::default(), |_| {
            Node::new("page").bg_rgb(0xabc123)
        })
        .into_session()?;
    session.render()?;
    let (server, worker) = Server::start(session, test_page());
    let (mut client, socket) = tokio::io::duplex(256);
    let shared = Arc::clone(&server);
    let task = tokio::spawn(async move { http::respond(socket, &shared, 42).await });
    client
        .write_all(b"GET /api/pixels?x=0&y=0&w=960&h=540&visualRevision=1 HTTP/1.1\r\n\r\n")
        .await?;
    // The first band cannot fit in the socket. Abort during its write.
    let mut prefix = [0; 256];
    client.read_exact(&mut prefix).await?;
    assert!(prefix.starts_with(b"HTTP/1.1 200 OK"));
    assert_eq!(server.images.available_permits(), 1);
    assert_eq!(
        server.image_requests.available_permits(),
        MAX_IMAGE_REQUESTS - 1
    );
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(server.images.available_permits(), 2);
    assert_eq!(
        server.image_requests.available_permits(),
        MAX_IMAGE_REQUESTS
    );
    let (status, _) = exchange(&server, "GET /api/info HTTP/1.1\r\n\r\n").await?;
    assert!(status.starts_with("HTTP/1.1 200 OK"));
    drop(server);
    worker.await?;
    Ok(())
}

#[tokio::test]
async fn hud_pixels_respect_requested_viewport_without_changing_the_session()
-> Result<(), Box<dyn std::error::Error>> {
    let mut session = Workbench::new("Viewport")
        .hud("shade", "Shade", Default::default(), |_| {
            Node::new("shade")
                .size(960, 540)
                .draw(|p| p.backdrop(forma_model::Rgba::rgba(0x123456, 112)))
        })
        .into_session()?;
    session.render()?;
    let (server, _worker) = Server::start(session, test_page());
    for (suffix, status) in [
        ("&viewport=4%3A3", 200),
        ("", 400),
        ("&viewport=invalid", 400),
        ("&viewport=16:10", 200),
    ] {
        let request = format!(
            "GET /api/pixels?x=959&y=599&w=1&h=1{suffix}&visualRevision=1 HTTP/1.1\r\n\r\n"
        );
        let (headers, pixels) = exchange(&server, &request).await?;
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {status}")),
            "{headers}"
        );
        if status == 200 {
            assert_eq!(
                pixels,
                [18, 52, 86, 112].repeat(usize::from(DENSITY).pow(2))
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn joining_tabs_read_one_publication_and_stale_commands_cannot_target_the_new_player()
-> Result<(), Box<dyn std::error::Error>> {
    let session = Workbench::new("Tabs")
        .screen(
            "one",
            "One",
            |_| Node::<()>::new("one").size(50, 50),
            |_, _| Ok(()),
        )
        .screen(
            "two",
            "Two",
            |_| Node::<()>::new("two").size(50, 50),
            |_, _| Ok(()),
        )
        .players(2)
        .into_session()?;
    let (server, _worker) = Server::start(session, test_page());
    let first = exchange(
        &server,
        "POST /api/render?client=1&motion=1 HTTP/1.1\r\n\r\n",
    )
    .await?
    .1;
    let joined = exchange(
        &server,
        "POST /api/render?client=2&entry=1&motion=0 HTTP/1.1\r\n\r\n",
    )
    .await?
    .1;
    assert_eq!(first, joined);
    let initial: serde_json::Value = serde_json::from_slice(&first)?;
    assert_eq!(initial["hostReducedMotion"], true);
    let (_, bytes) = send_input(
        &server,
        &json!({"kind":"player","slot":1,"reconnect":false}),
    )
    .await?;
    let switched: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(switched["player"], 1);
    assert_eq!(switched["baseVisualRevision"], initial["visualRevision"]);
    for event in [
        json!({"kind":"disconnect"}),
        json!({"kind":"open","index":1}),
        json!({"kind":"locale","tag":"zh-CN"}),
        json!({"kind":"reset"}),
        json!({"kind":"motion","reduced":false}),
        json!({"kind":"pause","paused":true}),
    ] {
        assert!(
            send_input(&server, &event)
                .await?
                .0
                .starts_with("HTTP/1.1 409")
        );
    }
    let download = exchange(
        &server,
        "GET /api/export?id=icon&connection=1&mount=1&visualRevision=1 HTTP/1.1\r\n\r\n",
    )
    .await?;
    assert!(download.0.starts_with("HTTP/1.1 409"));
    assert_eq!(
        exchange(&server, "POST /api/render HTTP/1.1\r\n\r\n")
            .await?
            .1,
        bytes
    );
    Ok(())
}

#[tokio::test]
async fn server_clock_has_one_owner_and_stops_without_visible_subscribers()
-> Result<(), Box<dyn std::error::Error>> {
    use tokio::time::{Duration, timeout};
    let session = Workbench::new("Clock")
        .on_tick(Duration::from_millis(12), |_| {})
        .hud("hud", "Clock", Default::default(), |_| Node::new("hud"))
        .into_session()?;
    let (server, _worker) = Server::start(session, test_page());
    let read = async |client: u64| -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let (_, json) = exchange(
            &server,
            &format!("POST /api/render?client={client} HTTP/1.1\r\n\r\n"),
        )
        .await?;
        Ok(serde_json::from_slice(&json)?)
    };
    let initial = read(1).await?;
    let mut a = server.renderer.subscribe(1);
    let mut b = server.renderer.subscribe(2);
    for subscription in [&mut a, &mut b] {
        timeout(
            Duration::from_secs(2),
            subscription
                .changes
                .wait_for(|n| matches!(n,render::Notification::Revision(r) if *r>=2)),
        )
        .await??;
    }
    let (_, bytes) = send_input(&server, &json!({"kind":"pause","paused":true})).await?;
    let paused: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(paused, read(2).await?);
    assert!(paused["elapsedMs"].as_u64().unwrap() > initial["elapsedMs"].as_u64().unwrap());
    let (_, bytes) = send_input(&server, &json!({"kind":"advance","millis":50})).await?;
    let step: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        step["elapsedMs"].as_u64().unwrap(),
        paused["elapsedMs"].as_u64().unwrap() + 50
    );
    let pixels = "GET /api/pixels?client=2&visualRevision=";
    let path = format!(
        "{pixels}{}&x=0&y=0&w=1&h=1 HTTP/1.1\r\n\r\n",
        paused["visualRevision"]
    );
    assert!(
        exchange(&server, &path)
            .await?
            .0
            .starts_with("HTTP/1.1 200")
    );
    assert_eq!(step, read(2).await?);
    assert!(
        exchange(&server, &path)
            .await?
            .0
            .starts_with("HTTP/1.1 409")
    );
    drop(a);
    drop(b);
    send_input(&server, &json!({"kind":"pause","paused":false})).await?;
    let stopped = read(1).await?;
    tokio::time::sleep(Duration::from_millis(45)).await;
    assert_eq!(read(1).await?, stopped);
    assert!(
        send_input(&server, &json!({"kind":"advance","millis":50}))
            .await?
            .0
            .starts_with("HTTP/1.1 409")
    );
    Ok(())
}

#[tokio::test]
async fn disconnecting_drag_owner_cancels_before_peer_takes_over()
-> Result<(), Box<dyn std::error::Error>> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let cancels = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&cancels);
    let session = Workbench::new("Disconnect")
        .screen(
            "canvas",
            "Canvas",
            |_| Node::new("target").size(40, 40).on_drag(()),
            move |ctx, ()| {
                if let forma_model::Input::Drag(event) = ctx.input()
                    && event.phase == forma_model::DragPhase::Cancel
                {
                    counted.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            },
        )
        .into_session()?;
    let (server, _worker) = Server::start(session, test_page());
    let owner = server.renderer.subscribe(1);
    let mut peer = server.renderer.subscribe(2);
    let read = async || -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let (_, bytes) = exchange(&server, "POST /api/render HTTP/1.1\r\n\r\n").await?;
        Ok(serde_json::from_slice(&bytes)?)
    };
    let start = |frame: &serde_json::Value| {
        json!({
            "kind":"drag","phase":"Start","generation":frame["generation"],
            "index":0,"start":[5,5],"end":[5,5]
        })
    };
    let (_, bytes) = send_input_as(&server, 1, &start(&read().await?)).await?;
    let active: serde_json::Value = serde_json::from_slice(&bytes)?;
    let revision = active["visualRevision"]
        .as_u64()
        .ok_or("missing revision")?;
    drop(owner);
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        peer.changes
            .wait_for(|n| matches!(n,render::Notification::Revision(r) if *r > revision)),
    )
    .await??;
    assert_eq!(cancels.load(Ordering::Relaxed), 1);
    let (status, _) = send_input_as(&server, 2, &start(&read().await?)).await?;
    assert!(status.starts_with("HTTP/1.1 200"));
    Ok(())
}
