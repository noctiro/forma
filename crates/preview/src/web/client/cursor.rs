//! Simulate the canvas cursor locally while keeping input at browser coordinates.
use super::{
    Ui, backend,
    data::{Frame, Presentation},
    element,
};
use crate::WorldHover;
use forma_model::{CANVAS_HEIGHT, CANVAS_WIDTH, CursorIcon, CursorStyle};
use forma_render::cursor;
use forma_runtime::pointer::CursorPredictor;
use leptos::prelude::*;
use std::time::Duration;
use wasm_bindgen::Clamped;
use web_sys::{HtmlCanvasElement, ImageData};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Game,
    Native,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hover {
    icon: Option<CursorIcon>,
    owner: Option<WorldHover>,
}

fn at(frame: &Frame, [x, y]: [i32; 2]) -> Hover {
    let covers = |r: &forma_model::Rect| r.contains(f64::from(x) + 0.5, f64::from(y) + 0.5);
    for target in frame.semantics.iter().filter_map(|s| s.target.as_ref()) {
        if target.regions.iter().any(covers) {
            return Hover {
                icon: target.cursor,
                owner: Some(WorldHover::Control(target.index)),
            };
        }
    }
    for (i, region) in frame.cursors.iter().enumerate().rev() {
        if region.regions.iter().any(covers) {
            return Hover {
                icon: region.icon,
                owner: Some(WorldHover::Hint(i)),
            };
        }
    }
    Hover {
        icon: Some(CursorIcon::Arrow),
        owner: None,
    }
}

fn css(icon: Option<CursorIcon>) -> &'static str {
    use CursorIcon::*;
    match icon {
        None => "none",
        Some(Arrow) => "default",
        Some(Pointer) => "pointer",
        Some(Text) => "text",
        Some(Crosshair) => "crosshair",
        Some(Grab) => "grab",
        Some(Grabbing) => "grabbing",
        Some(Move) => "move",
        Some(ResizeHorizontal) => "ew-resize",
        Some(ResizeVertical) => "ns-resize",
        Some(ResizeNwSe) => "nwse-resize",
        Some(ResizeNeSw) => "nesw-resize",
        Some(NotAllowed) => "not-allowed",
        Some(Wait) => "wait",
        Some(Progress) => "progress",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Simulation {
    icon: CursorIcon,
    style: CursorStyle,
    window: forma_runtime::WindowId,
    round_trip: Option<Duration>,
}

fn path_clear(frame: &Frame, area: forma_model::Rect) -> bool {
    let overlaps = |r: &forma_model::Rect| r.intersect(area).is_some();
    !frame
        .semantics
        .iter()
        .filter_map(|s| s.target.as_ref())
        .any(|t| t.regions.iter().any(overlaps))
        && !frame.cursors.iter().any(|c| c.regions.iter().any(overlaps))
        && !frame.scroll_regions.iter().any(|hint| hint.overlaps(area))
}

fn paint(sim: Simulation) -> Result<(), String> {
    let canvas = element::<HtmlCanvasElement>("cursor-tile").ok_or("Missing cursor canvas")?;
    let pixels = cursor::rgba(sim.icon, sim.style.palette);
    let side = u32::from(cursor::SIDE * cursor::DENSITY);
    let image = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&pixels), side, side)
        .map_err(|_| "Invalid cursor tile")?;
    backend::context(&canvas)?
        .put_image_data(&image, 0., 0.)
        .map_err(|_| "Cursor drawing failed".into())
}

#[component]
pub(super) fn CursorLayer(ui: Ui) -> impl IntoView {
    let hover = Memo::new(move |_| {
        let point = ui.point.get()?;
        if ui.picking.get() {
            return None;
        }
        ui.snapshot.with(|s| {
            let frame = s.frame.as_ref()?;
            if let Some(drag) = ui.drag.get() {
                let target = drag.target(frame)?;
                return Some(Hover {
                    icon: target.drag_cursor,
                    owner: Some(WorldHover::Control(target.index)),
                });
            }
            Some(at(frame, point.map(|v| v.floor() as i32)))
        })
    });
    let sim = Memo::new(move |_| {
        if ui.cursor_mode.get() == Mode::Native {
            return None;
        }
        let hint = hover.get()?;
        ui.snapshot.with(|s| {
            if s.presentation != Presentation::Screen {
                return None;
            }
            let frame = s.frame.as_ref()?;
            let predict = frame.allows_cursor_prediction
                && hint.owner.is_none()
                && ui.pressed.get().is_none()
                && !s.reduced_motion
                && !ui.motion.get();
            Some(Simulation {
                icon: hint.icon?,
                style: frame.cursor_style,
                window: s.window_id(),
                round_trip: predict.then(|| Duration::from_millis(ui.cursor_rtt_ms.get().into())),
            })
        })
    });
    let shown = RwSignal::new(None::<[f32; 2]>);
    let tile = Memo::new(move |_| sim.get().map(|s| (s.icon, s.style.palette)));
    let ready = RwSignal::new(false);
    Effect::new(move |_| {
        let key = tile.get();
        ready.set(key.is_some() && sim.get_untracked().is_some_and(|s| paint(s).is_ok()));
    });
    let show = move |measured: [f32; 2], display: [f32; 2]| {
        let offset = (display[0] - measured[0]).hypot(display[1] - measured[1]);
        if ui.cursor_offset.get_untracked() != offset {
            ui.cursor_offset.set(offset);
        }
        let next = Some(cursor::snapped_position(display));
        if shown.get_untracked() != next {
            shown.set(next);
        }
    };
    Effect::new(move |_| {
        let Some(sim) = sim.get() else {
            shown.set(None);
            ui.cursor_offset.set(0.);
            return;
        };
        let predictor = StoredValue::new_local(CursorPredictor::default());
        // Recheck moving controls immediately without restarting the timer or
        // treating a new snapshot as a mouse sample.
        if sim.round_trip.is_some() {
            Effect::new(move |_| {
                ui.snapshot.with(|s| {
                    if let Some(frame) = &s.frame {
                        predictor.update_value(|tracker| {
                            if let Some(p) = tracker.revalidate(|area| path_clear(frame, area)) {
                                show(p, p);
                            }
                        });
                    }
                });
            });
        }
        let sample = move || {
            let Some(p) = ui.point.get_untracked() else {
                return;
            };
            let mut display = p;
            if let Some(round_trip) = sim.round_trip
                && let Some(clock) = window().performance()
            {
                let now = Duration::from_secs_f64(clock.now() / 1000.);
                ui.snapshot.with_untracked(|s| {
                    if let Some(frame) = &s.frame {
                        predictor.update_value(|tracker| {
                            tracker.sample(now, p, round_trip, |area| path_clear(frame, area));
                            display = tracker.display_position(p);
                        });
                    }
                });
            }
            show(p, display);
        };
        sample();
        if let Ok(timer) = set_interval_with_handle(sample, Duration::from_millis(50)) {
            on_cleanup(move || timer.clear());
        }
    });
    let native = Memo::new(move |_| {
        if ui.picking.get() {
            return "crosshair";
        }
        if ready.get() && sim.get().is_some() {
            return "none";
        }
        hover.get().map_or("default", |h| css(h.icon))
    });
    Effect::new(move |_| {
        let value = native.get();
        if let Some(canvas) = element::<web_sys::HtmlElement>("canvas") {
            let _ = canvas.style().set_property("cursor", value);
        }
    });
    let style = move || {
        let Some(([x, y], sim)) = shown.get().zip(sim.get()).filter(|_| ready.get()) else {
            return "display:none".to_string();
        };
        let size = f32::from(cursor::SIDE) * sim.style.size.scale();
        let w = f32::from(CANVAS_WIDTH);
        let h = f32::from(CANVAS_HEIGHT);
        format!(
            "left:{}%;top:{}%;width:{}%;height:{}%",
            x * 100. / w,
            y * 100. / h,
            size * 100. / w,
            size * 100. / h
        )
    };
    let side = cursor::SIDE * cursor::DENSITY;
    view! {
        <div id="cursor-layer" aria-hidden="true">
            <canvas id="cursor-tile" width=side height=side style=style></canvas>
        </div>
    }
}
