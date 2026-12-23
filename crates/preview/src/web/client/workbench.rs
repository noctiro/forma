use super::{
    Request, Ui,
    canvas::Canvas,
    element,
    inspector::{Inspector, Layers, layer_index},
    preference, save,
};
use leptos::{ev, prelude::*};

#[component]
pub(super) fn Workbench(ui: Ui, live: bool) -> impl IntoView {
    let expanded = RwSignal::new(false);
    let layers = layer_index(ui);
    let blocked = move || !ui.delivery.get().ready();
    Effect::new(move |_| {
        let index = ui.entry.get();
        ui.info.with_value(|info| {
            if let Some(meta) = info.entries.get(index) {
                document().set_title(&format!("{} | {}", meta.title, info.title));
                save("entry", &meta.id);
            }
        });
    });
    Effect::new(move |_| {
        if let Some(body) = document().body() {
            let _ = body
                .class_list()
                .toggle_with_force("expanded", expanded.get());
            let _ = body
                .class_list()
                .toggle_with_force("still", ui.motion.get());
        }
    });
    let escape = window_event_listener(ev::keydown, move |event| {
        if event.key() == "Escape" && ui.picking.get_untracked() {
            ui.picking.set(false);
            if let Some(button) = element::<web_sys::HtmlElement>("pick") {
                let _ = button.focus();
            }
        }
    });
    on_cleanup(move || escape.remove());
    view! {
        <header>
            <strong><span class="mark" aria-hidden="true"></span>"Forma "<small>"Workbench"</small></strong>
            <span id="app-title">{ui.info.with_value(|info| info.title.clone())}</span>
            <span id="connection">{if live { "Live" } else { "Offline WASM" }}</span>
            {(ui.info.with_value(|info| info.players) > 1).then(|| view! {
                <select aria-label="Preview player" id="player" disabled=blocked
                    prop:value=move || ui.snapshot.with(|s| s.player.to_string())
                    on:change=move |event| {
                        if let Ok(slot) = event_target_value(&event).parse() {
                            ui.input(Request::Player { slot, reconnect: false });
                        }
                    }>
                    {(0..ui.info.with_value(|i| i.players)).map(|slot| view! {
                        <option value=slot>{format!("Player {}", slot + 1)}</option>
                    }).collect_view()}
                </select>
                <button id="compare" disabled=blocked
                    aria-pressed=move ||ui.snapshot.with(|s|s.comparison.is_some().to_string())
                    on:click=move |_| {
                        let slot = ui.snapshot.with_untracked(|s| s.comparison.is_none().then_some(usize::from(s.player == 0)));
                        ui.input(Request::Compare { slot });
                    }>"Compare"</button>
                <button disabled=blocked on:click=move |_| {
                    let slot = ui.snapshot.with_untracked(|s| s.player);
                    ui.input(Request::Player { slot, reconnect: true });
                }>"Reconnect"</button>
                <button disabled=blocked on:click=move |_| ui.input(Request::Disconnect {})>"Disconnect"</button>
            })}
            <button id="reset" disabled=blocked title="Restore the initial model and clear activity"
                on:click=move |_| ui.input(Request::Reset {})>"Reset"</button>
            <button id="expand" aria-pressed=move || expanded.get().to_string()
                on:click=move |_| expanded.update(|v| *v = !*v)>
                {move || if expanded.get() { "Restore" } else { "Expand" }}
            </button>
            {move || ui.delivery.get().failed().then(|| view! {
                <span role="alert">{move || ui.error.get()}</span>
                <button id="retry" on:click=move |_| ui.send(super::Command::Retry { recover: true })>"Retry render"</button>
            })}
        </header>
        <main inert=blocked style:visibility=move || ui.delivery.get().isolated().then_some("hidden")>
            <nav aria-label="Project"><Directory ui=ui/><Layers ui=ui layers=layers/></nav>
            <section class="stage" aria-labelledby="title"><Stage ui=ui/><Activity ui=ui/></section>
            <Inspector ui=ui layers=layers/>
        </main>
    }
}

#[component]
fn Directory(ui: Ui) -> impl IntoView {
    let filter = RwSignal::new(String::new());
    let visible = Memo::new(move |_| {
        let query = filter.get();
        ui.info.with_value(|info| {
            info.entries
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    (query.is_empty()
                        || [&item.id, &item.title]
                            .into_iter()
                            .chain(item.group.as_ref())
                            .any(|text| text.to_lowercase().contains(&query)))
                    .then_some(i)
                })
                .collect::<Vec<_>>()
        })
    });
    view! {
        <section>
            <h2>"Views "<small id="entry-count">{move || visible.with(Vec::len)}</small></h2>
            <input type="search" id="filter" placeholder="Find a view…" aria-label="Find a view" autocomplete="off"
                on:input=move |e| filter.set(event_target_value(&e).trim().to_lowercase())/>
            <div id="entries">
                {move || visible.with(|indices| ui.info.with_value(|info| {
                    let mut group = None;
                    indices.iter().map(|&i| {
                        let item = &info.entries[i];
                        let heading = item.group.as_deref().filter(|_| item.group.as_deref() != group);
                        group = item.group.as_deref();
                        view! {
                            {heading.map(|text| view! { <div class="group-label">{text.to_owned()}</div> })}
                            <button data-entry=i aria-current=move || (ui.entry.get() == i).then_some("page")
                                on:click=move |_| ui.input(Request::Open {index: i})>
                                <small>{format!("{i:02}")}</small>{item.title.clone()}
                            </button>
                        }
                    }).collect_view()
                }))}
            </div>
            <p id="empty-views" hidden=move || !visible.with(Vec::is_empty)>"No matching views"</p>
        </section>
    }
}

#[component]
fn Stage(ui: Ui) -> impl IntoView {
    let zoom = RwSignal::new(None::<f64>);
    let backdrop = RwSignal::new(preference("backdrop").unwrap_or_else(|| "checker".into()));
    let size = move || {
        ui.snapshot.with(|s| {
            if s.world.is_some() {
                return Some(zoom.get().map_or_else(
                    || "--ratio:1.777778".into(),
                    |z| format!("--ratio:1.777778;inline-size:{}px", 960. * z),
                ));
            }
            s.frame.as_ref().map(|f| {
                let screen = if s.presentation.uses_canvas() {
                    ui.viewport.get().bounds()
                } else {
                    f.bounds()
                };
                let ratio = f64::from(screen.width) / f64::from(screen.height);
                zoom.get().map_or_else(
                    || format!("--ratio:{ratio}"),
                    |z| {
                        format!(
                            "--ratio:{ratio};inline-size:{}px",
                            f64::from(screen.width) * z
                        )
                    },
                )
            })
        })
    };
    view! {
        <div class="toolbar">
            <h1 id="title" tabindex="-1">{move || ui.title()}</h1>
            <button id="pick" aria-pressed=move || ui.picking.get().to_string()
                title="Pick a layer without activating it" disabled=move || ui.snapshot.with(|s| s.frame.is_none())
                on:click=move |_| ui.picking.update(|p| *p = !*p)>"Inspect"</button>
            <label class="select-wrap" for="viewport" hidden=move ||ui.snapshot.with(|s|!s.presentation.uses_canvas())>"Viewport"
                <select id="viewport" prop:value=move ||ui.viewport.get().label()
                    on:change=move |e|if let Some(v)=crate::PreviewViewport::parse(&event_target_value(&e)){
                        ui.requested_viewport.set_value(v);ui.send(super::Command::Repaint);
                    }>
                    {crate::PreviewViewport::ALL.into_iter().map(|v|view!{<option value=v.label()>{v.label()}</option>}).collect_view()}
                </select>
            </label>
            <label class="select-wrap" for="zoom">"Zoom"
                <select id="zoom" on:change=move |e| zoom.set(event_target_value(&e).parse().ok())>
                    <option value="fit">"Fit"</option>
                    {["0.5", "1", "1.5", "2", "3"].into_iter().zip(["50%", "100%", "150%", "200%", "300%"])
                        .map(|(value, text)| view! { <option value=value>{text}</option> }).collect_view()}
                </select>
            </label>
            <select id="backdrop" aria-label="Backdrop" prop:value=move || backdrop.get()
                on:change=move |e| {
                    let value = event_target_value(&e);
                    save("backdrop", &value);
                    backdrop.set(value);
                }>
                <option value="checker">"Checkerboard"</option><option value="sky">"Day sky"</option>
                <option value="sunset">"Sunset"</option><option value="night">"Night"</option>
                <option value="stone">"Dark stone"</option>
                <option value="depth">"Depth test"</option>
            </select>
        </div>
        <div class="viewport" data-backdrop=move || backdrop.get()
            class:comparing=move || ui.snapshot.with(|s| s.comparison.is_some())
            class:reverse=move || ui.snapshot.with(|s| s.comparison.is_some_and(|other| other < s.player))>
            <article class="active-pane" style=size>
                <span class="player-label" hidden=move || ui.snapshot.with(|s| s.comparison.is_none())>
                    {move || ui.snapshot.with(|s| format!("Player {} · Active", s.player+1))}
                </span>
                <super::post::Scene ui=ui backdrop=backdrop/><Canvas ui=ui/>
            </article>
            <article class="other-pane" hidden=move || ui.snapshot.with(|s| s.comparison.is_none())>
                <span class="player-label">{move || ui.snapshot.with(|s| s.comparison.map(|p| format!("Player {}", p+1)))}</span>
                <div inert=true>
                    <div hidden=move ||ui.snapshot.with(|s| s.peer.as_ref().is_none_or(|p| p.frame.is_none() || p.world.is_some()))>
                        <canvas id="peer-image" width="0"></canvas>
                    </div>
                    <super::world::WorldCanvas ui=ui peer=true/>
                    <super::form::PeerFields ui=ui/>
                    {move ||ui.snapshot.with(|s|s.peer_error.clone())}
                </div>
                <button id="focus-peer" aria-label="Focus other player"
                    on:click=move |_| if let Some(slot)=ui.snapshot.with_untracked(|s| s.comparison) {
                        ui.input(Request::Player {slot, reconnect:false});
                    }></button>
            </article>
        </div>
        <div class="readout">
            <p id="hint">{move || if ui.picking.get() { "Select a layer on the canvas · Esc to resume" }
                else { "Tab to enter · Arrows to navigate · Enter to activate" }}</p>
            <code id="point">{move || ui.point.get().map(|[x,y]| {
                let (x,y) = (x.floor() as i32,y.floor() as i32);
                if ui.cursor_mode.get() == super::cursor::Mode::Game && ui.snapshot.with(|s| s.presentation == super::data::Presentation::Screen) {
                    format!("{x}, {y} · lead {:.1} px",ui.cursor_offset.get())
                } else {format!("{x}, {y}")}
            })}</code>
        </div>
    }
}

#[component]
fn Activity(ui: Ui) -> impl IntoView {
    let inspect = RwSignal::new(false);
    let status = move || {
        ui.error.get().unwrap_or_else(|| {
            ui.snapshot.with(|s| {
                s.status
                    .clone()
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| {
                        if s.properties.is_empty() {
                            ui.title()
                        } else {
                            s.properties
                                .iter()
                                .map(|(k, v)| format!("{k}: {v}"))
                                .collect::<Vec<_>>()
                                .join(" · ")
                        }
                    })
            })
        })
    };
    view! {
        <section class="console" aria-label="Runtime">
            <div class="console-bar">
                <h2>"Activity"</h2>
                <small id="timing">{move || ui.snapshot.with(|s| format!("#{} / {} · {} · {:.1} ms",
                    s.generation, s.visual_revision, s.damage_name(), ui.timing.get()))}</small>
                <button id="pause" aria-pressed=move || ui.paused.get().to_string()
                    on:click=move |_| ui.input(Request::Pause { paused: !ui.paused.get_untracked() })>
                    {move || if ui.paused.get() {"Resume"} else {"Pause clock"}}
                </button>
                <button id="step" disabled=move || !ui.paused.get()
                    on:click=move |_| ui.input(Request::Advance { millis: 50 })>"Step 50 ms"</button>
            </div>
            <output id="status" aria-live="polite">{status}</output>
            <ol id="history" aria-label="Recent activity">
                {move || ui.history.with(|items| items.iter().map(|value| view! { <li>{value.clone()}</li> }).collect_view())}
            </ol>
            <details on:toggle=move |e| inspect.set(event_target::<web_sys::HtmlDetailsElement>(&e).open())>
                <summary>"Frame JSON"</summary>
                <pre id="payload">{move || inspect.get().then(|| ui.snapshot.with(|s| s.frame.as_ref().map(|f| f.payload())))}</pre>
            </details>
        </section>
    }
}
