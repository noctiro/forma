//! Serialize borrowed frame data directly into the outgoing snapshot.
use crate::{PreviewApp, PreviewDownload, PreviewState, PreviewSurface};
use forma_assets::DENSITY;
use forma_model::{Control, Fx, MouseButton, NativeForm, Rect, Role, Shortcut};
use forma_render::{Damage, GlyphStream};
use forma_runtime::input::{self, KeyHint};
use serde::{Serialize, ser::SerializeSeq};
use std::{borrow::Cow, collections::BTreeMap};

// The common clickable target needs no extra fields. Explicit null hides the cursor.
fn is_pointer(cursor: &Option<forma_model::CursorIcon>) -> bool {
    *cursor == Some(forma_model::CursorIcon::Pointer)
}

#[derive(Default)]
struct Keys([bool; Shortcut::ALL.len()]);

impl Serialize for Keys {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            Shortcut::ALL
                .into_iter()
                .filter(|key| self.0[*key as usize]),
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Target<'frame> {
    #[serde(skip_serializing_if = "is_pointer")]
    cursor: Option<forma_model::CursorIcon>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drag_cursor: Option<forma_model::CursorIcon>,
    index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    panel: Option<usize>,
    focusable: bool,
    drag: bool,
    primary: bool,
    secondary: bool,
    shortcuts: Keys,
    keys: Keys,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<serde_json::Value>,
    regions: Cow<'frame, [Rect]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Node<'frame> {
    key: &'frame str,
    label: &'frame str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'frame str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<forma_model::RangeValue>,
    role: Role,
    state: Control,
    interaction: forma_model::InteractionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<Target<'frame>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Budget {
    glyphs: usize,
    max_glyphs: usize,
    bytes: usize,
    max_bytes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(bound(serialize = ""))]
struct Frame<'frame, A: PreviewApp> {
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<&'frame GlyphStream>,
    #[serde(skip_serializing_if = "Option::is_none")]
    planes: Option<&'frame [forma_render::WorldPlane]>,
    width: i32,
    height: i32,
    density: u16,
    budget: Budget,
    semantics: Nodes<'frame, A>,
    #[serde(
        serialize_with = "serialize_cursors",
        skip_serializing_if = "<[forma_projection::CursorRegion]>::is_empty"
    )]
    cursors: &'frame [forma_projection::CursorRegion],
    cursor_style: forma_model::CursorStyle,
    allows_cursor_prediction: bool,
    modal: Option<&'frame str>,
    boxes: Cow<'frame, [forma_projection::BoxInfo]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scroll_regions: Vec<forma_render::ScrollHint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_bytes: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(bound(serialize = ""))]
struct Snapshot<'frame, A: PreviewApp> {
    damage: Damage,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    post_effects: &'frame [forma_model::PostEffectId],
    next_ms: Option<u32>,
    entry: usize,
    mount: u64,
    connection: u64,
    player: usize,
    presentation: crate::protocol::Presentation,
    generation: u32,
    visual_revision: u64,
    base_visual_revision: u64,
    elapsed_ms: u64,
    focused: Option<usize>,
    frame: Option<Frame<'frame, A>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    form: Option<&'frame NativeForm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    form_number_scale: Option<i32>,
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<crate::PreviewNotes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    world: Option<&'frame crate::WorldScene>,
    properties: Vec<(String, String)>,
    downloads: Vec<PreviewDownload>,
    client_locale: &'static str,
    locale: &'static str,
    direction: &'static str,
    locales: Vec<&'static str>,
    reduced_motion: bool,
    paused: bool,
    host_reduced_motion: bool,
    world_hover: Option<crate::WorldHover>,
}

// Keep only one target and its optional debug payload live during serialization.
struct Nodes<'frame, A: PreviewApp> {
    app: &'frame A::Local,
    surface: &'frame PreviewSurface<A::Action>,
    entries: &'frame [forma_projection::Semantics],
    feedback: Option<forma_render::CanvasFeedback<'frame>>,
}

impl<'frame, A: PreviewApp> Serialize for Nodes<'frame, A> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let PreviewSurface::World(world) = self.surface {
            let mut nodes = serializer.serialize_seq(None)?;
            for (i, ([x, y, _, _], panel)) in world.panels.iter().enumerate() {
                Nodes::<A> {
                    app: self.app,
                    surface: self.surface,
                    entries: panel.semantics(),
                    feedback: Some(panel.feedback()),
                }
                .append(&mut nodes, [*x, *y], Some(i))?;
            }
            return nodes.end();
        }
        let mut nodes = serializer.serialize_seq(Some(self.entries.len()))?;
        self.append(&mut nodes, [0, 0], None)?;
        nodes.end()
    }
}

impl<'frame, A: PreviewApp> Nodes<'frame, A> {
    fn append<S: serde::ser::SerializeSeq>(
        &self,
        nodes: &mut S,
        offset: [i32; 2],
        panel: Option<usize>,
    ) -> Result<(), S::Error> {
        let app = self.app;
        let surface = self.surface;
        let page = match (surface, panel) {
            (PreviewSurface::World(world), Some(i)) => world.panels.get(i).map(|(_, p)| p),
            _ => None,
        };
        let action = |index, button| match page {
            Some(p) => p.action_for(index, button),
            None => surface.action_for(index, button),
        };
        // Only dialogs split a target into independently ordered native tiles.
        let mut tiles = BTreeMap::<usize, Vec<Rect>>::new();
        if let PreviewSurface::NativeDialog(frame) = surface {
            for tile in frame.hotspots() {
                tiles.entry(tile.target.0).or_default().push(tile.bounds);
            }
        }
        let mut regions = |index: usize| -> Option<Cow<'frame, [Rect]>> {
            match surface {
                PreviewSurface::Screen(frame) => Some(Cow::Borrowed(&frame.target(index)?.regions)),
                PreviewSurface::World(_) => Some(Cow::Borrowed(&page?.target(index)?.regions)),
                PreviewSurface::NativeDialog(_) => tiles.remove(&index).map(Cow::Owned),
                PreviewSurface::Hud(_) | PreviewSurface::NativeForm(_) => None,
            }
        };
        let hints = match surface {
            PreviewSurface::Screen(frame) => Some(input::key_hints(frame)),
            _ => None,
        };
        for entry in self.entries {
            let target = if let Some(id) = entry.target
                && let Some(regions) = regions(id.0)
            {
                let index = id.0;
                let primary = action(index, MouseButton::Primary);
                let mut keys = Keys::default();
                let mut shortcuts = Keys::default();
                if let Some(hint) = &hints {
                    for key in Shortcut::ALL {
                        if let Some(route) = hint(index, key) {
                            keys.0[key as usize] = true;
                            shortcuts.0[key as usize] = route == KeyHint::Activate;
                        }
                    }
                }
                let hit = match surface {
                    PreviewSurface::Screen(frame) => frame.target(index),
                    PreviewSurface::World(_) => page.and_then(|p| p.target(index)),
                    _ => None,
                };
                let mut regions = regions;
                if offset != [0, 0] {
                    for r in regions.to_mut() {
                        r.left += offset[0];
                        r.top += offset[1];
                    }
                }
                Some(Target {
                    index,
                    panel,
                    cursor: hit.map_or(Some(forma_model::CursorIcon::Pointer), |hit| hit.cursor),
                    drag_cursor: hit.and_then(|hit| hit.drag_action.and(hit.drag_cursor)),
                    focusable: match surface {
                        PreviewSurface::Screen(frame) => frame
                            .target(index)
                            .is_some_and(forma_projection::Hit::focusable),
                        PreviewSurface::World(_) => false,
                        _ => true,
                    },
                    primary: primary.is_some(),
                    secondary: action(index, MouseButton::Secondary).is_some(),
                    shortcuts,
                    keys,
                    drag: matches!(surface, PreviewSurface::Screen(frame) if frame.drag_action(index).is_some()),
                    action: primary.and_then(|action| app.debug_action(action)),
                    regions,
                })
            } else {
                None
            };
            nodes.serialize_element(&Node {
                key: &entry.key,
                label: &entry.label,
                description: entry.description.as_deref(),
                role: entry.role,
                range: entry.range,
                state: entry.state,
                interaction: self
                    .feedback
                    .map(|value| value.state(&entry.key))
                    .unwrap_or_default(),
                target,
            })?;
        }
        Ok(())
    }
}

fn serialize_cursors<S: serde::Serializer>(
    cursors: &[forma_projection::CursorRegion],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Hint<'a> {
        icon: Option<forma_model::CursorIcon>,
        regions: &'a [Rect],
    }
    serializer.collect_seq(cursors.iter().map(|hint| Hint {
        icon: hint.icon,
        regions: &hint.regions,
    }))
}

fn build_frame<'frame, A: PreviewApp>(
    world: Option<&crate::WorldScene>,
    app: &'frame A::Local,
    surface: &'frame PreviewSurface<A::Action>,
    feedback: Option<forma_render::CanvasFeedback<'frame>>,
) -> Option<Frame<'frame, A>> {
    let (width, height) = world
        .map(|s| (s.size[0], s.size[1]))
        .or_else(|| surface.dimensions().map(|(w, h)| (w.into(), h.into())))?;
    let (mut boxes, scroll_regions, title_bytes, budget) = match surface {
        PreviewSurface::Screen(frame) | PreviewSurface::Hud(frame) => (
            frame.layout_boxes(),
            frame.scroll_hints().collect(),
            Some(frame.stream().title_nbt_bytes()),
            frame.budget(),
        ),
        PreviewSurface::NativeDialog(frame) => {
            (frame.layout_boxes(), Vec::new(), None, frame.budget())
        }
        PreviewSurface::World(world) => (
            world.active()?.layout_boxes(),
            world
                .panels
                .iter()
                .flat_map(|(_, p)| p.scroll_hints())
                .collect(),
            None,
            world.active()?.profile().budget,
        ),
        PreviewSurface::NativeForm(_) => return None,
    };
    let (stream, planes, semantics, glyphs, bytes) = match surface {
        PreviewSurface::Screen(frame) | PreviewSurface::Hud(frame) => {
            let stream = frame.stream();
            (
                Some(stream),
                None,
                frame.semantics.as_ref(),
                stream.glyphs,
                stream.bytes,
            )
        }
        PreviewSurface::NativeDialog(frame) => {
            let stream = frame.stream();
            (
                Some(stream),
                None,
                frame.semantics.as_ref(),
                stream.glyphs,
                stream.bytes,
            )
        }
        PreviewSurface::World(world) => {
            let frame = world.active()?;
            let planes = frame.planes();
            let glyphs = planes.iter().map(|plane| plane.stream.glyphs).sum();
            let bytes = planes.iter().map(|plane| plane.stream.bytes).sum();
            (None, Some(planes), frame.semantics(), glyphs, bytes)
        }
        PreviewSurface::NativeForm(_) => return None,
    };
    if let PreviewSurface::World(world) = surface {
        let panels = &world.panels;
        if panels.len() > 1 {
            let mut output = Vec::new();
            for ([x, y, _, _], panel) in panels {
                let base = output.len();
                for mut node in panel.layout_boxes().iter().cloned() {
                    node.parent = node.parent.map(|i| i + base);
                    for r in [&mut node.bounds, &mut node.clip] {
                        r.left += x;
                        r.top += y;
                    }
                    output.push(node);
                }
            }
            boxes = Cow::Owned(output);
        }
    }
    Some(Frame {
        stream,
        planes,
        width,
        height,
        density: DENSITY,
        budget: Budget {
            glyphs,
            max_glyphs: budget.glyphs,
            bytes,
            max_bytes: budget.component_bytes,
        },
        cursors: match surface {
            PreviewSurface::Screen(frame) => frame.cursor_regions(),
            PreviewSurface::World(world) => world.active()?.cursor_regions(),
            _ => &[],
        },
        cursor_style: match surface {
            PreviewSurface::Screen(frame) => frame.cursor_style,
            PreviewSurface::World(world) => forma_model::CursorStyle {
                palette: world.active()?.cursor_palette,
                ..Default::default()
            },
            _ => Default::default(),
        },
        allows_cursor_prediction: matches!(surface, PreviewSurface::Screen(frame) if frame.allows_cursor_prediction()),
        semantics: Nodes {
            app,
            surface,
            entries: semantics,
            feedback: feedback.or_else(|| match surface {
                PreviewSurface::Screen(frame) | PreviewSurface::Hud(frame) => {
                    Some(frame.feedback())
                }
                PreviewSurface::World(world) => Some(world.active()?.feedback()),
                _ => None,
            }),
        },
        modal: match surface {
            PreviewSurface::Screen(frame) => frame.modal.as_deref(),
            _ => None,
        },
        boxes,
        scroll_regions,
        title_bytes,
    })
}

pub(crate) struct Update<'a> {
    pub reduced_motion: bool,
    pub next_update: Option<std::time::Duration>,
    pub locale: forma_i18n::Localizer,
    pub damage: Damage,
    pub revision: forma_runtime::Revision,
    pub focused: Option<usize>,
    pub feedback: Option<forma_render::CanvasFeedback<'a>>,
    pub paused: bool,
    pub host_reduced_motion: bool,
    pub world_hover: Option<crate::WorldHover>,
}

// A borrowed projection preserves the frame shape. Keep only the encoded
// length so the next local update can allocate its output in one step.
#[derive(Default)]
pub(crate) struct Encoder {
    size: usize,
}

pub(crate) struct Encoded {
    pub(crate) json: String,
    pub(crate) revision: forma_runtime::Revision,
    pub(crate) downloads: Vec<PreviewDownload>,
    pub(crate) next_delay: Option<std::time::Duration>,
}

impl Encoder {
    pub(crate) fn encode<A: PreviewApp>(
        &mut self,
        app: &A::Local,
        ctx: crate::PreviewContext<'_, A::Shared>,
        player: usize,
        surface: &PreviewSurface<A::Action>,
        update: Update<'_>,
    ) -> Result<Encoded, String> {
        let Update {
            reduced_motion,
            next_update,
            locale,
            damage,
            revision,
            focused,
            feedback,
            paused,
            host_reduced_motion,
            world_hover,
        } = update;
        let window = ctx.window;
        let elapsed_ms = u64::try_from(ctx.now.as_millis()).unwrap_or(u64::MAX);
        let meta = app.meta(ctx);
        let world = app.shared_world_scene();
        let frame = build_frame::<A>(world.as_deref(), app, surface, feedback);
        let (presentation, form) = match surface {
            PreviewSurface::Screen(_) => (crate::protocol::Presentation::Screen, None),
            PreviewSurface::Hud(_) => (crate::protocol::Presentation::Hud, None),
            PreviewSurface::NativeDialog(_) => (crate::protocol::Presentation::NativeDialog, None),
            PreviewSurface::World(_) => (crate::protocol::Presentation::WorldPanel, None),
            PreviewSurface::NativeForm(form) => {
                (crate::protocol::Presentation::NativeForm, Some(form))
            }
        };
        let generation =
            u32::try_from(revision.interaction).map_err(|_| "input generation exhausted")?;
        let effects = if matches!(surface, PreviewSurface::Screen(_)) {
            app.post_effects()
        } else {
            Default::default()
        };
        let snapshot = Snapshot {
            damage,
            post_effects: effects.as_slice(),
            next_ms: next_update.map(|delay| {
                delay
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .clamp(1, u128::from(u32::MAX)) as u32
            }),
            entry: app.active_entry(),
            connection: window.connection.0,
            player,
            mount: window.mount.0,
            presentation,
            generation,
            visual_revision: revision.visual,
            base_visual_revision: revision.visual.saturating_sub(1),
            elapsed_ms,
            focused,
            frame,
            form,
            form_number_scale: form.map(|_| Fx::SCALE),
            status: meta.status,
            notes: app.notes(),
            world: world.as_deref(),
            properties: meta.properties,
            downloads: meta.downloads,
            client_locale: app.client_locale().tag(),
            locale: locale.tag(),
            direction: locale.direction().as_str(),
            locales: app
                .catalog()
                .into_iter()
                .flat_map(|c| c.locales().map(forma_i18n::Localizer::tag))
                .collect(),
            reduced_motion,
            paused,
            host_reduced_motion,
            world_hover,
        };
        let json = if feedback.is_some() {
            // Leave room for changes to revision digits, indices and flags.
            let mut bytes = Vec::with_capacity(self.size.saturating_add(64));
            serde_json::to_writer(&mut bytes, &snapshot).map_err(|e| e.to_string())?;
            String::from_utf8(bytes).map_err(|e| e.to_string())?
        } else {
            serde_json::to_string(&snapshot).map_err(|e| e.to_string())?
        };
        self.size = json.len();
        Ok(Encoded {
            json,
            revision,
            downloads: snapshot.downloads,
            next_delay: next_update,
        })
    }
}
