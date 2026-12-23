use forma::preview::{PreviewApp, PreviewBundle, PreviewSession};
use serde_json::Value;
use std::{env, fs};

pub fn start_with<A: PreviewApp>(
    app: A,
    title: &str,
    build: impl FnOnce(&A) -> PreviewBundle,
) -> (PreviewSession<A>, Value) {
    let bundle = if let Some(path) = env::var_os("FORMA_PREVIEW_BUNDLE") {
        PreviewBundle::decode(&fs::read(path).unwrap()).unwrap()
    } else {
        build(&app)
    };
    let mut session = PreviewSession::with_app(app, bundle);
    let info: Value = serde_json::from_str(&session.info().unwrap()).unwrap();
    assert_eq!(info["title"], title);
    let initial = render(&mut session);
    let frame = &initial["frame"];
    let dimension = |key: &str| {
        u32::try_from(frame[key].as_u64().unwrap() * frame["density"].as_u64().unwrap()).unwrap()
    };
    let (width, height) = (dimension("width"), dimension("height"));
    let pixels = session.pixels_hd().unwrap();
    assert!(width > 0 && height > 0);
    assert_eq!(pixels.len(), width as usize * height as usize * 4);
    (session, initial)
}

pub fn render(session: &mut PreviewSession<impl PreviewApp>) -> Value {
    serde_json::from_str(&session.render().unwrap()).unwrap()
}

pub fn click(
    session: &mut PreviewSession<impl PreviewApp>,
    state: &Value,
    target: impl Fn(&Value) -> bool,
) -> Value {
    let node = state["frame"]["semantics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| !node["target"].is_null() && target(node))
        .expect("missing control");
    let generation = serde_json::from_value(state["generation"].clone()).unwrap();
    let index = serde_json::from_value(node["target"]["index"].clone()).unwrap();
    if let Some(panel) = node["target"]["panel"].as_u64() {
        session
            .dispatch_panel_for_test(generation, panel as usize, index)
            .unwrap();
    } else {
        session.dispatch(generation, index).unwrap();
    }
    render(session)
}
