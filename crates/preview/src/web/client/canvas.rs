//! Transparent semantic controls live above a pixel canvas. Their keys preserve
//! keyboard focus across paints while hit geometry follows the current frame.
use super::super::semantics::ButtonState;
use super::{
    Request, Ui,
    data::{Frame, Node, Presentation, Snapshot, Target},
    element,
    form::Fields,
    inspector::{Overlay, choose},
};
use forma_model::{Direction, DragPhase, Rect, Role, Shortcut};
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, KeyboardEvent, MouseEvent, PointerEvent, WheelEvent};

#[derive(Clone)]
pub(super) struct Drag {
    pointer: i32,
    key: Arc<str>,
    index: usize,
    generation: u32,
    start: [i32; 2],
    primary: bool,
    started: bool,
}

fn position(frame: &Frame, event: &MouseEvent) -> Option<[f32; 2]> {
    let bounds = element::<HtmlElement>("canvas")?.get_bounding_client_rect();
    if bounds.width() == 0. || bounds.height() == 0. {
        return None;
    }
    Some([
        ((f64::from(event.client_x()) - bounds.left()) * f64::from(frame.width) / bounds.width())
            as f32,
        ((f64::from(event.client_y()) - bounds.top()) * f64::from(frame.height) / bounds.height())
            as f32,
    ])
}

fn pixel(position: [f32; 2]) -> [i32; 2] {
    position.map(|v| v.floor() as i32)
}

fn coords(frame: &Frame, event: &MouseEvent) -> Option<[i32; 2]> {
    position(frame, event).map(pixel)
}

fn point(ui: Ui, event: &MouseEvent) -> Option<[i32; 2]> {
    ui.snapshot.with_untracked(|s| {
        let frame = s.frame.as_ref()?;
        coords(frame, event).filter(|[x, y]| frame.bounds().contains((*x).into(), (*y).into()))
    })
}

pub(super) fn style(rect: Rect, parent: Rect) -> String {
    let x = 100. / f64::from(parent.width.max(1));
    let y = 100. / f64::from(parent.height.max(1));
    format!(
        "left:{}%;top:{}%;width:{}%;height:{}%",
        f64::from(rect.left - parent.left) * x,
        f64::from(rect.top - parent.top) * y,
        f64::from(rect.width) * x,
        f64::from(rect.height) * y
    )
}

// A new frame can move or restyle controls without changing the keyed list.
type ControlKey = (forma_runtime::WindowId, usize, usize, Arc<str>, bool);

fn control_keys(ui: Ui) -> Memo<Vec<ControlKey>> {
    fn keys(s: &Snapshot) -> impl Iterator<Item = (usize, usize, &str, bool)> {
        s.frame
            .iter()
            .flat_map(|f| &f.semantics)
            .enumerate()
            .filter_map(|(position, node)| {
                let slider = node.role == Role::Slider && node.range.is_some();
                Some((
                    position,
                    node.target.as_ref()?.index,
                    node.key.as_str(),
                    slider,
                ))
            })
    }
    Memo::new_owning(move |previous: Option<Vec<ControlKey>>| {
        if ui.delivery.get().isolated() {
            return (Vec::new(), true);
        }
        ui.snapshot.with(|s| {
            let window = s.window_id();
            if let Some(old) = previous
                && old.first().is_none_or(|(id, ..)| *id == window)
                && keys(s).eq(old
                    .iter()
                    .map(|(_, p, i, key, slider)| (*p, *i, key.as_ref(), *slider)))
            {
                return (old, false);
            }
            (
                keys(s)
                    .map(|(p, i, key, slider)| (window, p, i, Arc::from(key), slider))
                    .collect(),
                true,
            )
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PressSource {
    Pointer(i32),
    Enter,
    Space,
}

impl PressSource {
    fn key(event: &KeyboardEvent) -> Option<Self> {
        match event.key().as_str() {
            "Enter" => Some(Self::Enter),
            " " => Some(Self::Space),
            _ => None,
        }
    }
}

fn press_feedback(ui: Ui, index: usize, source: PressSource) {
    let s = ui.snapshot.get_untracked();
    if matches!(s.presentation, Presentation::Screen)
        && !ui.picking.get_untracked()
        && ui.pressed.get_untracked().is_none()
    {
        ui.pressed.set(Some(source));
        ui.input(Request::Pressed {
            generation: s.generation,
            index: Some(index),
        });
    }
}

pub(super) fn release_feedback(ui: Ui) {
    if ui.pressed.get_untracked().is_some() {
        ui.pressed.set(None);
        ui.input(Request::Pressed {
            generation: ui.snapshot.with_untracked(|s| s.generation),
            index: None,
        });
    }
}

#[component]
pub(super) fn Canvas(ui: Ui) -> impl IntoView {
    let blur = window_event_listener(leptos::ev::blur, move |_| {
        ui.cancel_gesture();
    });
    on_cleanup(move || blur.remove());
    let release = window_event_listener(leptos::ev::pointerup, move |event| {
        if owns_pointer(ui, &event) {
            release_feedback(ui);
        }
    });
    on_cleanup(move || release.remove());
    // Enter can move focus before the corresponding keyup.
    let key_release = window_event_listener(leptos::ev::keyup, move |event| {
        if let Some(key) = PressSource::key(&event)
            && ui.pressed.get_untracked() == Some(key)
        {
            release_feedback(ui);
        }
    });
    on_cleanup(move || key_release.remove());
    let hover = move |position: Option<[f32; 2]>| {
        ui.point.set(position);
        let point = position.map(pixel);
        let s = ui.snapshot.get_untracked();
        if s.presentation == Presentation::Screen
            && !ui.picking.get_untracked()
            && ui.drag.with_untracked(Option::is_none)
        {
            ui.hover(Request::Hover {
                generation: s.generation,
                point,
                scroll: [0, 0],
            });
        }
    };
    let spatial = move || ui.snapshot.with(|s| s.presentation == Presentation::Screen);
    let uses_canvas = move || ui.snapshot.with(|s| s.presentation.uses_canvas());
    let image_label = move || {
        let text = ui.snapshot.with(|s| {
            s.frame.as_ref().map(|frame| {
                frame
                    .semantics
                    .iter()
                    .filter(|node| {
                        node.role == Role::Label && node.target.is_none() && !node.label.is_empty()
                    })
                    .map(|node| node.label.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ")
            })
        });
        text.filter(|label| !label.is_empty())
            .unwrap_or_else(|| ui.title())
    };
    let controls = control_keys(ui);
    view! {
        <div lang=move ||ui.snapshot.with(|s|s.locale.clone()) dir=move ||ui.snapshot.with(|s|s.direction.clone())
            role="img" aria-label=image_label hidden=move || ui.snapshot.with(|s| s.frame.is_none() && s.world.is_none())>
            <div hidden=move ||ui.snapshot.with(|s|s.world.is_some())>
                <canvas id="image" width="0"></canvas>
            </div>
            <super::world::WorldCanvas ui=ui/>
        </div>
        <div id="canvas" hidden=move ||ui.snapshot.with(|s|s.world.is_some()) style=move ||uses_canvas().then(||{
            let vp=ui.viewport.get();
            format!("position:absolute;{}",style(vp.fitted(),vp.bounds()))
        }).or_else(||ui.snapshot.with(|s|s.frame.as_ref().map(|_|"position:absolute;inset:0".to_owned()))) class:hits=move || ui.regions.get() class:picking=move || ui.picking.get()
            tabindex=move || (spatial() && ui.snapshot.with(|s| {
                s.frame.as_ref().is_some_and(|frame| !frame.scroll_regions.is_empty())
            })).then_some(0)
            on:keydown=move |e| {
                if e.target() == e.current_target() {
                    navigate(ui, None, &e);
                }
            }
            on:pointerdown=move |e| {
                ui.point.set(ui.snapshot.with_untracked(|s|position(s.frame.as_ref()?, &e)));
            }
            on:pointermove=move |e| {
                let pos = ui.snapshot.with_untracked(|s| position(s.frame.as_ref()?, &e));
                if let Some(mut drag) = ui.drag.get_untracked().filter(|d| d.pointer == e.pointer_id()) {
                    ui.point.set(pos);
                    if let Some(end) = pos.map(pixel)
                        && (drag.started || end != drag.start)
                    {
                        if !drag.started {
                            ui.input(drag.request(DragPhase::Start, drag.start));
                            drag.started = true;
                            ui.drag.set(Some(drag.clone()));
                        }
                        ui.hover(drag.request(DragPhase::Move, end));
                    }
                } else {
                    hover(pos.filter(|[x,y]|ui.snapshot.with_untracked(|s|
                        s.frame.as_ref().is_some_and(|f|f.bounds().contains(f64::from(*x),f64::from(*y))))));
                }
            }
            on:pointerleave=move |_| hover(None)
            on:wheel=move |e| wheel(ui, &e)
            on:contextmenu=move |e| secondary(ui, &e)
            on:pointerup=move |e| {
                if !owns_pointer(ui, &e) { return; }
                release_feedback(ui);
                end_drag(ui, &e);
                ui.point.set(ui.snapshot.with_untracked(|s| {
                    let frame = s.frame.as_ref()?;
                    position(frame,&e).filter(|[x,y]|frame.bounds().contains(f64::from(*x),f64::from(*y)))
                }));
            }
            on:pointercancel=move |e| {
                if owns_pointer(ui, &e) { ui.cancel_gesture(); }
            }
            on:lostpointercapture=move |e| {
                if ui.drag.with_untracked(|d| d.as_ref().is_some_and(|drag| drag.pointer == e.pointer_id())) {
                    ui.cancel_gesture();
                }
            }
            on:click=move |e| {
                if ui.picking.get_untracked() && let Some([x,y]) = point(ui, &e) {
                    let hit = ui.snapshot.with_untracked(|s| s.boxes().iter()
                        .filter(|b| b.clip.contains(x.into(), y.into()) && b.bounds.contains(x.into(), y.into()))
                        .max_by_key(|b| b.layer).map(|b| b.key.clone()));
                    choose(ui, hit.unwrap_or_default());
                }
            }>

            <div id="buttons" inert=move || ui.picking.get()
                role=move || spatial().then_some("toolbar") aria-label=move || spatial().then(|| ui.title())>
                <For each=move || controls.get() key=ControlKey::clone
                    children=move |(_,position,index,key,slider)| view! { <Action ui=ui position=position index=index name=key slider=slider/> }/>
                <Fields ui=ui/>
            </div>
            <Overlay ui=ui/>
            <super::cursor::CursorLayer ui=ui/>
        </div>
    }
}

pub(super) fn wheel_delta(event: &WheelEvent) -> [i32; 2] {
    let delta = |v: f64| if v == 0. { 0 } else { v.signum() as i32 * 24 };
    let dx = delta(if event.shift_key() && event.delta_x() == 0. {
        event.delta_y()
    } else {
        event.delta_x()
    });
    let dy = if event.shift_key() {
        0
    } else {
        delta(event.delta_y())
    };
    [dx, dy]
}

fn wheel(ui: Ui, event: &WheelEvent) {
    if ui.picking.get_untracked() || ui.drag.with_untracked(Option::is_some) {
        return;
    }
    let Some([x, y]) = point(ui, event) else {
        return;
    };
    let [dx, dy] = wheel_delta(event);
    let s = ui.snapshot.get_untracked();
    if s.frame
        .as_ref()
        .is_some_and(|f| forma_render::ScrollHint::accepts(&f.scroll_regions, [x, y], [dx, dy]))
    {
        event.prevent_default();
        ui.input(Request::Hover {
            generation: s.generation,
            point: Some([x, y]),
            scroll: [dx, dy],
        });
    }
}

fn secondary(ui: Ui, event: &MouseEvent) {
    if ui.picking.get_untracked() || ui.drag.with_untracked(Option::is_some) {
        return;
    }
    let s = ui.snapshot.get_untracked();
    if matches!(s.presentation, Presentation::Screen)
        && let Some(point) = point(ui, event)
    {
        event.prevent_default();
        ui.input(Request::Secondary {
            generation: s.generation,
            point,
            shift: event.shift_key(),
        });
    }
}

impl Drag {
    // Wire events use the original generation and index. Presentation follows
    // the current control by key even if the start handler reordered the tree.
    pub(super) fn target<'a>(&self, frame: &'a Frame) -> Option<&'a Target> {
        frame
            .semantics
            .iter()
            .find(|n| n.key == *self.key)?
            .target
            .as_ref()
            .filter(|t| t.drag)
    }

    fn request(&self, phase: DragPhase, end: [i32; 2]) -> Request {
        Request::Drag {
            phase,
            generation: self.generation,
            index: self.index,
            start: self.start,
            end,
        }
    }
}

fn owns_pointer(ui: Ui, event: &PointerEvent) -> bool {
    ui.pressed.get_untracked() == Some(PressSource::Pointer(event.pointer_id()))
}

pub(super) fn release_capture(ui: Ui) -> Option<Drag> {
    // Clear ownership first. Releasing a capture can deliver lostpointercapture.
    let drag = ui.drag.write().take();
    ui.pressed.set(None);
    if let Some(drag) = &drag
        && let Some(canvas) = document().get_element_by_id("canvas")
    {
        let _ = canvas.release_pointer_capture(drag.pointer);
    }
    drag
}

impl Ui {
    pub(super) fn cancel_gesture(self) {
        release_feedback(self);
        if let Some(drag) = self.clear_pointer()
            && drag.started
        {
            self.input(drag.request(DragPhase::Cancel, drag.start));
        }
    }
}

fn end_drag(ui: Ui, event: &PointerEvent) {
    let Some(drag) = ui
        .drag
        .get_untracked()
        .filter(|d| d.pointer == event.pointer_id())
    else {
        return;
    };
    let Some(end) = ui
        .snapshot
        .with_untracked(|s| coords(s.frame.as_ref()?, event))
    else {
        ui.cancel_gesture();
        return;
    };
    ui.drag.set(None);
    if !drag.started && drag.primary && drag.start == end {
        ui.input(Request::Press {
            generation: drag.generation,
            index: drag.index,
            point: drag.start,
            shift: event.shift_key(),
        });
        return;
    }
    // A quick release may arrive without an intervening pointermove.
    if !drag.started {
        ui.input(drag.request(DragPhase::Start, drag.start));
    }
    ui.input(drag.request(DragPhase::End, end));
}

fn navigate(ui: Ui, index: Option<usize>, event: &KeyboardEvent) {
    if event.default_prevented() || event.alt_key() || event.meta_key() || event.ctrl_key() {
        return;
    }
    let key = match event.key().as_str() {
        "Escape" if !ui.picking.get_untracked() => Shortcut::Escape,
        "Home" => Shortcut::Home,
        "End" => Shortcut::End,
        "PageUp" => Shortcut::PageUp,
        "PageDown" => Shortcut::PageDown,
        _ => {
            let direction = match event.key().as_str() {
                "ArrowUp" => Direction::Up,
                "ArrowDown" => Direction::Down,
                "ArrowLeft" => Direction::Left,
                "ArrowRight" => Direction::Right,
                _ => return,
            };
            Shortcut::new(direction, event.shift_key())
        }
    };
    let s = ui.snapshot.get_untracked();
    let handled = match index {
        None => s.frame.as_ref().is_some_and(|frame| {
            if key == Shortcut::Escape {
                frame
                    .semantics
                    .iter()
                    .any(|node| node.target.as_ref().is_some_and(|t| t.keys.contains(&key)))
            } else {
                !frame.scroll_regions.is_empty()
            }
        }),
        Some(index) => s
            .node(index)
            .and_then(|node| node.target.as_ref())
            .is_some_and(|target| target.focusable && target.keys.contains(&key)),
    };
    if s.presentation == Presentation::Screen && handled {
        event.prevent_default();
        ui.log(format!("Key · {key:?}"));
        ui.input(Request::Navigate {
            generation: s.generation,
            key,
        });
    }
}

fn activate(ui: Ui, index: usize, event: &MouseEvent) {
    if ui.picking.get_untracked() {
        return;
    }
    let s = ui.snapshot.get_untracked();
    let Some(target) = s.node(index).and_then(|node| node.target.as_ref()) else {
        return;
    };
    if !target.primary || (target.drag && event.detail() != 0) {
        return;
    }
    let generation = s.generation;
    if event.detail() != 0
        && let Some([x, y]) = point(ui, event)
        && let Some(tile) = event
            .target()
            .and_then(|e| e.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| el.get_attribute("data-tile"))
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|i| target.regions.get(i))
    {
        let point = [
            x.clamp(tile.left, tile.right() - 1),
            y.clamp(tile.top, tile.bottom() - 1),
        ];
        ui.input(Request::Press {
            generation,
            index,
            point,
            shift: event.shift_key(),
        });
    } else {
        ui.input(Request::Dispatch { generation, index });
    }
}

fn control_at(s: &Snapshot, position: usize) -> Option<(&Frame, &Node, &Target)> {
    let frame = s.frame.as_ref()?;
    let node = frame.semantics.get(position)?;
    Some((frame, node, node.target.as_ref()?))
}

#[derive(Default)]
struct HitArea {
    canvas: Rect,
    bounds: Rect,
    tiles: Vec<Rect>,
}

// Only geometry changes need percentage styles or new hit-test elements.
fn hit_area(ui: Ui, position: usize) -> Memo<HitArea> {
    Memo::new_owning(move |previous: Option<HitArea>| {
        ui.snapshot.with(|s| {
            let Some((frame, _, target)) = control_at(s, position) else {
                return (HitArea::default(), true);
            };
            let canvas = frame.bounds();
            if let Some(area) = previous
                && area.canvas == canvas
                && area.tiles == target.regions
            {
                return (area, false);
            }
            let bounds = target
                .regions
                .iter()
                .copied()
                .reduce(Rect::union)
                .unwrap_or_default();
            (
                HitArea {
                    canvas,
                    bounds,
                    tiles: target.regions.clone(),
                },
                true,
            )
        })
    })
}

#[derive(PartialEq, Eq, Default)]
struct ActionInfo {
    label: String,
    description: Option<String>,
    state: ButtonState,
    range: Option<forma_model::RangeValue>,
    focusable: bool,
    primary: bool,
    drag: bool,
    tabindex: Option<i32>,
}

#[component]
fn Action(ui: Ui, position: usize, index: usize, name: Arc<str>, slider: bool) -> impl IntoView {
    let area = hit_area(ui, position);
    let info = Memo::new(move |_| {
        ui.snapshot.with(|s| {
            let Some((_, node, target)) = control_at(s, position) else {
                return ActionInfo::default();
            };
            let spatial = s.presentation == Presentation::Screen;
            ActionInfo {
                label: node.label.clone(),
                description: node.description.clone(),
                state: ButtonState::new(node.role, node.state),
                range: node.range,
                focusable: target.focusable,
                primary: target.primary,
                drag: target.drag,
                tabindex: if !target.focusable || (spatial && s.focused != Some(index)) {
                    Some(-1)
                } else {
                    spatial.then_some(0)
                },
            }
        })
    });
    let key = Arc::clone(&name);
    let start = move |e: PointerEvent| {
        if ui.pressed.get_untracked().is_some() {
            return;
        }
        if e.button() == 0 || e.button() == 2 {
            press_feedback(ui, index, PressSource::Pointer(e.pointer_id()));
        }
        if !info.with_untracked(|b| b.drag) || ui.picking.get_untracked() || e.button() != 0 {
            return;
        }
        if let Some(start) = point(ui, &e)
            && let Some(canvas) = document().get_element_by_id("canvas")
            && canvas.set_pointer_capture(e.pointer_id()).is_ok()
        {
            ui.drag.set(Some(Drag {
                started: false,
                key: Arc::clone(&key),
                pointer: e.pointer_id(),
                index,
                start,
                generation: ui.snapshot.with_untracked(|s| s.generation),
                primary: info.with_untracked(|b| b.primary),
            }));
        }
    };
    let common = view! {
        <{..} data-index=index data-key=name data-drag=move || info.with(|b| b.drag.then_some("true"))
            tabindex=move || info.with(|b| b.tabindex)
            aria-label=move || info.with(|b| b.label.clone()) aria-description=move || info.with(|b| b.description.clone())
            style=move || area.with(|a| style(a.bounds, a.canvas))
            on:pointerdown=start on:click=move |e| activate(ui, index, &e)
            on:keydown=move |e| {
                if !slider && !e.repeat() && let Some(key) = PressSource::key(&e) {
                    press_feedback(ui, index, key);
                }
                navigate(ui, Some(index), &e)
            }
            on:focus=move |_| {
                let s = ui.snapshot.get_untracked();
                if s.presentation == Presentation::Screen && info.with_untracked(|b| b.focusable) && s.focused != Some(index) {
                    ui.log(format!("Focus · {}", info.with_untracked(|b| b.label.clone())));
                    ui.input(Request::Focus {generation: s.generation, index});
                }
            }/>
    };
    let tiles = move || {
        area.with(|a| {
            a.tiles
                .iter()
                .enumerate()
                .map(|(i, &tile)| {
                    view! {
                        <span data-tile=i style=style(tile, a.bounds)></span>
                    }
                })
                .collect_view()
        })
    };
    if slider {
        // A native range input cannot contain the clipped hit tiles.
        view! {
            <div role="slider"
                aria-valuemin=move || info.with(|b| b.range.map(|r| r.min))
                aria-valuemax=move || info.with(|b| b.range.map(|r| r.max))
                aria-valuenow=move || info.with(|b| b.range.map(|r| r.value))
                {..common}>{tiles}</div>
        }
        .into_any()
    } else {
        view! {
            <button role=move || info.with(|b| b.state.role)
                aria-pressed=move || info.with(|b| b.state.pressed)
                aria-checked=move || info.with(|b| b.state.checked)
                aria-current=move || info.with(|b| b.state.current)
                aria-expanded=move || info.with(|b| b.state.expanded)
                {..common}>{tiles}</button>
        }
        .into_any()
    }
}
