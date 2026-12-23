//! A local renderer below the transparent HUD. Its clock never sends UI requests.
pub(super) mod gpu;
mod renderer;
use super::Ui;
use leptos::prelude::*;
use renderer::{Backdrop, Renderer, SceneSettings};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{HtmlCanvasElement, ResizeObserver};

struct LayoutWatch {
    observer: ResizeObserver,
    _callback: Closure<dyn Fn()>,
}
impl Drop for LayoutWatch {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

fn settings(
    canvas: &HtmlCanvasElement,
    backdrop: &str,
    connection: u64,
    reduced: bool,
) -> Option<SceneSettings> {
    let rect = canvas.get_bounding_client_rect();
    let scale = window().device_pixel_ratio();
    let size = [rect.width(), rect.height()].map(|n| (n * scale).round() as u32);
    if size.contains(&0) {
        return None;
    }
    let css = window().get_computed_style(canvas).ok()??;
    let color = |name| {
        let hex = css.get_property_value(name).unwrap_or_default();
        let rgb = u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).unwrap_or_default();
        [16, 8, 0].map(|shift| ((rgb >> shift) & 255) as f32 / 255.)
    };
    Some(SceneSettings {
        size,
        mode: match backdrop {
            "checker" => Backdrop::Checker,
            "depth" => Backdrop::Depth,
            _ => Backdrop::Gradient,
        },
        top: color("--top"),
        bottom: color("--bottom"),
        cell: 12. * scale as f32,
        connection,
        reduced,
    })
}

#[component]
pub(super) fn Scene(ui: Ui, backdrop: RwSignal<String>) -> impl IntoView {
    let canvas = NodeRef::<leptos::html::Canvas>::new();
    let changed = RwSignal::new(0u32);
    let invalidate = move || changed.update(|v| *v = v.wrapping_add(1));
    let lost = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let visible = RwSignal::new(false);
    let requested = ui.field(|s| &s.post_effects);
    let partition = Memo::new(move |_| {
        requested.with(|items| {
            ui.info.with_value(|info| {
                items
                    .iter()
                    .filter(|id| !info.post.effects.get(*id).is_some_and(Vec::is_empty))
                    .cloned()
                    .partition::<Vec<_>, _>(|id| !info.post.external.contains(id))
            })
        })
    });
    let ids = Memo::new(move |_| partition.with(|(active, _)| active.clone()));
    let warning = move || {
        partition.with(|(_, missing)| {
            (!missing.is_empty()).then(|| format!("No preview for {}", missing.join(", ")))
        })
    };
    let connection = ui.field(|s| &s.connection);
    let motion = ui.field(|s| &s.reduced_motion);
    let frame = RwSignal::new(0u32);
    let theme = window_event_listener(leptos::ev::resize, move |_| invalidate());
    on_cleanup(move || theme.remove());
    Effect::new(move |_| {
        let element = canvas.get()?;
        let callback = Closure::<dyn Fn()>::new(invalidate);
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref()).ok()?;
        observer.observe(&element);
        Some(LayoutWatch {
            observer,
            _callback: callback,
        })
    });
    let config = Memo::new(move |_| {
        let scene = backdrop.get();
        if lost.get() {
            return None;
        }
        changed.track();
        ui.palette_revision.track();
        settings(&canvas.get()?, &scene, connection.get(), motion.get())
    });
    let mut renderer: Option<Renderer> = None;
    let mut stamp = None;
    let mut last_step = ui.steps.get_untracked();
    let mut seconds = 0f64;
    let mut last_frame = 0;
    Effect::new(move |_| {
        let delivery = ui.delivery.get();
        if !delivery.ready() {
            stamp = None;
            if delivery.isolated() {
                if let Some(r) = renderer.as_mut() {
                    r.idle();
                }
                visible.set(false);
                seconds = 0.;
            }
            return;
        }
        let step = ui.steps.get();
        let advance = step.wrapping_sub(last_step);
        let stepped = advance != 0;
        last_step = step;
        // Observe the stack independently of geometry. Two non-empty stacks
        // can have identical scene settings even while the clock is paused.
        let empty = ids.with(Vec::is_empty);
        let Some(settings) = config.get().filter(|s| !empty || s.mode == Backdrop::Depth) else {
            if lost.get() {
                renderer = None;
            } else if let Some(r) = renderer.as_mut() {
                r.idle();
            }
            stamp = None;
            visible.set(false);
            error.set(
                lost.get()
                    .then(|| "WebGL context lost. Waiting for restoration.".to_string()),
            );
            return;
        };
        if !ui.visible.get() {
            stamp = None;
            return;
        }
        let Some(canvas) = canvas.get_untracked() else {
            return;
        };
        let now = window().performance().map_or(0., |p| p.now());
        let paused = ui.paused.get();
        let tick = frame.get();
        let time_changed = tick != last_frame && !paused;
        last_frame = tick;
        let refresh = ids.with_untracked(|active| {
            renderer.as_ref().is_none_or(|r| {
                !visible.get_untracked() || r.settings != settings || *active != r.ids
            })
        });
        if paused {
            stamp = None;
        }
        if stepped {
            seconds += advance as f64 / 1000.;
        } else if time_changed && let Some(last) = stamp {
            seconds += (now - last) / 1000.;
        }
        seconds %= 1200.;
        let draw = || -> Result<(), String> {
            if renderer
                .as_ref()
                .is_none_or(|r| r.settings.size != settings.size)
            {
                canvas.set_width(settings.size[0]);
                canvas.set_height(settings.size[1]);
            }
            match &mut renderer {
                Some(r) if r.settings != settings => r.reset_scene(settings),
                None => renderer = Some(Renderer::new(&canvas, settings)?),
                _ => {}
            }
            let current = renderer.as_mut().ok_or("missing renderer")?;
            if refresh {
                ids.with_untracked(|active| {
                    ui.info.with_value(|i| current.configure(active, &i.post))
                })?;
            }
            if refresh || time_changed || stepped {
                current.render(seconds as f32, refresh, stepped || !paused)?;
            }
            if current.dynamic() && !paused {
                stamp = Some(now);
                let handle = request_animation_frame_with_handle(move || {
                    frame.update(|v| *v = v.wrapping_add(1))
                })
                .map_err(|_| "cannot request animation frame")?;
                on_cleanup(move || handle.cancel());
            } else {
                stamp = None;
            }
            Ok(())
        };
        match draw() {
            Ok(()) => {
                if refresh {
                    visible.set(true);
                    error.set(None);
                }
            }
            Err(message) => {
                renderer = None;
                visible.set(false);
                error.set(Some(message));
            }
        }
    });
    view! {
        <canvas id="scene" node_ref=canvas aria-hidden="true"
            style:visibility=move || if visible.get() {"visible"} else {"hidden"}
            on:webglcontextlost=move |event: web_sys::Event| {event.prevent_default(); lost.set(true);}
            on:webglcontextrestored=move |_: web_sys::Event| lost.set(false)></canvas>
        {move || error.get().or_else(warning).map(|message|view! { <output id="scene-error" role="status">{message}</output> })}
    }
}
