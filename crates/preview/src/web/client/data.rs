//! Owned browser view of the session protocol. Keep large glyph streams opaque
//! until the user opens the JSON inspector.
use crate::{PreviewDownload, session::SessionInfo};
use forma_model::{Control, InteractionState, NativeForm, Rect, Role, Shortcut};
use forma_projection::BoxInfo;
use forma_render::Damage;
use forma_runtime::{ConnectionId, MountId, WindowId};
use serde::Deserialize;
use serde_json::value::RawValue;

pub(super) type Info = SessionInfo<String>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub comparison: Option<usize>,
    pub peer: Option<Box<Snapshot>>,
    pub peer_error: Option<String>,
    pub damage: Damage,
    #[serde(default)]
    pub post_effects: Vec<String>,
    pub next_ms: Option<u32>,
    pub entry: usize,
    pub mount: u64,
    pub connection: u64,
    pub player: usize,
    pub presentation: Presentation,
    pub generation: u32,
    pub visual_revision: u64,
    pub base_visual_revision: u64,
    pub paused: bool,
    pub elapsed_ms: u64,
    pub focused: Option<usize>,
    pub frame: Option<Frame>,
    pub form: Option<NativeForm>,
    pub status: Option<String>,
    pub notes: Option<crate::PreviewNotes>,
    pub world: Option<crate::WorldScene>,
    pub world_inspection: Option<String>,
    pub properties: Vec<(String, String)>,
    pub downloads: Vec<PreviewDownload>,
    pub client_locale: String,
    pub locale: String,
    pub direction: String,
    pub locales: Vec<String>,
    pub reduced_motion: bool,
    pub host_reduced_motion: bool,
}

pub(super) use crate::protocol::Presentation;
impl Presentation {
    pub(super) fn uses_canvas(self) -> bool {
        matches!(self, Self::Screen | Self::Hud)
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Screen => "Screen",
            Self::Hud => "HUD",
            Self::WorldPanel => "World Panel",
            Self::NativeDialog => "Native Dialog",
            Self::NativeForm => "Native Form",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Frame {
    pub stream: Option<Box<RawValue>>,
    pub planes: Option<Vec<Box<RawValue>>>,
    pub width: i32,
    pub height: i32,
    pub density: u16,
    pub budget: Budget,
    pub semantics: Vec<Node>,
    #[serde(default)]
    pub cursors: Vec<CursorRegion>,
    pub cursor_style: forma_model::CursorStyle,
    pub allows_cursor_prediction: bool,
    pub boxes: Vec<BoxInfo>,
    #[serde(default)]
    pub scroll_regions: Vec<forma_render::ScrollHint>,
    pub title_bytes: Option<usize>,
}

#[derive(Deserialize)]
pub(super) struct CursorRegion {
    pub icon: Option<forma_model::CursorIcon>,
    pub regions: Vec<Rect>,
}

impl Frame {
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn payload(&self) -> String {
        let pretty = |raw: &RawValue| {
            let value = serde_json::from_str::<serde_json::Value>(raw.get())?;
            serde_json::to_string_pretty(&value)
        };
        if let Some(stream) = &self.stream {
            return pretty(stream).unwrap_or_default();
        }
        self.planes
            .as_ref()
            .map(|planes| {
                let items = planes
                    .iter()
                    .filter_map(|p| pretty(p).ok())
                    .collect::<Vec<_>>();
                format!("[\n{}\n]", items.join(",\n"))
            })
            .unwrap_or_default()
    }
}

impl Snapshot {
    pub(super) fn wake_ms(&self) -> Option<u32> {
        self.next_ms
            .into_iter()
            .chain(self.peer.as_ref().and_then(|p| p.next_ms))
            .min()
    }
    pub fn window_id(&self) -> WindowId {
        WindowId {
            connection: ConnectionId(self.connection),
            mount: MountId(self.mount),
        }
    }

    pub fn damage_name(&self) -> &'static str {
        match self.damage {
            Damage::None => "none",
            Damage::Full => "full",
            Damage::Regions(_) => "regions",
        }
    }

    pub fn node(&self, index: usize) -> Option<&Node> {
        self.frame
            .as_ref()?
            .semantics
            .iter()
            .find(|n| n.target.as_ref().is_some_and(|t| t.index == index))
    }

    pub fn boxes(&self) -> &[BoxInfo] {
        self.frame.as_ref().map_or(&[], |f| f.boxes.as_slice())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Budget {
    pub glyphs: usize,
    pub max_glyphs: usize,
    pub bytes: usize,
    pub max_bytes: usize,
}

#[derive(Deserialize)]
pub(super) struct Node {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub role: Role,
    pub range: Option<forma_model::RangeValue>,
    pub state: Control,
    pub interaction: InteractionState,
    pub target: Option<Target>,
}

fn pointer() -> Option<forma_model::CursorIcon> {
    Some(forma_model::CursorIcon::Pointer)
}

#[derive(Deserialize)]
pub(super) struct Target {
    #[serde(default = "pointer")]
    pub cursor: Option<forma_model::CursorIcon>,
    #[serde(rename = "dragCursor")]
    pub drag_cursor: Option<forma_model::CursorIcon>,
    pub index: usize,
    pub focusable: bool,
    pub primary: bool,
    pub secondary: bool,
    pub drag: bool,
    pub keys: Vec<Shortcut>,
    pub shortcuts: Vec<Shortcut>,
    pub action: Option<serde_json::Value>,
    pub regions: Vec<Rect>,
}
