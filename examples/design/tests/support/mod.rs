use forma::preview::{PreviewApp, PreviewBundle, PreviewSession, Workbench};
use serde_json::Value;
use std::{env, fs};

pub fn start() -> (PreviewSession<Workbench>, Value) {
    // Each test gets its own session. Compile the shared resources only once.
    static BUNDLE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let app = forma_design::workbench().unwrap();
    let bytes = BUNDLE.get_or_init(|| {
        if let Some(path) = env::var_os("FORMA_PREVIEW_BUNDLE") {
            return fs::read(path).unwrap();
        }
        let atlas = app.build_atlas().unwrap();
        let post = forma::post::compile(app.post_resources())
            .unwrap()
            .into_preview();
        PreviewBundle::encode_with_post(&atlas, &post).unwrap()
    });
    let bundle = PreviewBundle::decode(bytes).unwrap();
    let mut session = PreviewSession::with_app(app, bundle);
    let info: Value = serde_json::from_str(&session.info().unwrap()).unwrap();
    assert_eq!(info["title"], "Design");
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
