use super::{
    Command, Request, Ui,
    canvas::style,
    data::{Frame, Node, Presentation},
    preference, save,
};
use forma_model::{Insets, Rect};
use forma_projection::BoxInfo;
use forma_render::Damage;
use leptos::prelude::*;

pub(super) fn choose(ui: Ui, key: String) {
    ui.snapshot.with_untracked(|s| {
        let boxes = s.boxes();
        let mut parent = boxes.iter().find(|b| b.key == key).and_then(|b| b.parent);
        ui.collapsed.update(|set| {
            while let Some(index) = parent {
                let Some(item) = boxes.get(index) else { break };
                set.remove(&item.key);
                parent = item.parent.filter(|p| *p < index);
            }
        });
    });
    ui.selected.set(key);
    request_animation_frame(|| {
        if let Ok(Some(row)) = document().query_selector("#layers [aria-current]") {
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Nearest);
            row.scroll_into_view_with_scroll_into_view_options(&options);
        }
    });
}

#[derive(PartialEq, Eq)]
pub(super) struct Layer {
    key: String,
    parent: Option<usize>,
}

#[derive(Clone, Copy, Default)]
struct Row {
    depth: usize,
    visible: bool,
    expanded: bool,
    parent: bool,
}

// Both the tree and the picker use the same index. Pointer feedback and
// animation frames usually change neither the keys nor their parent links.
pub(super) fn layer_index(ui: Ui) -> Memo<Vec<Layer>> {
    Memo::new_owning(move |previous: Option<Vec<Layer>>| {
        ui.snapshot.with(|s| {
            let boxes = s.boxes();
            if let Some(layers) = previous
                && layers.len() == boxes.len()
                && layers
                    .iter()
                    .zip(boxes)
                    .all(|(a, b)| a.key == b.key && a.parent == b.parent)
            {
                return (layers, false);
            }
            (
                boxes
                    .iter()
                    .map(|b| Layer {
                        key: b.key.clone(),
                        parent: b.parent,
                    })
                    .collect(),
                true,
            )
        })
    })
}

// Parents come from the layout tree. A slash in a key has no structural meaning.
#[component]
pub(super) fn Layers(ui: Ui, layers: Memo<Vec<Layer>>) -> impl IntoView {
    let filter = RwSignal::new(String::new());
    let rows = move || {
        layers.with(|items| {
            let query = filter.get();
            let filtering = !query.is_empty();
            let mut rows = vec![Row::default(); items.len()];
            for (i, item) in items.iter().enumerate().rev() {
                rows[i].visible |= !filtering || item.key.to_lowercase().contains(&query);
                if let Some(parent) = item.parent {
                    rows[parent].parent = true;
                    rows[parent].visible |= rows[i].visible;
                }
            }
            ui.collapsed.with(|collapsed| {
                for (i, item) in items.iter().enumerate() {
                    rows[i].expanded = filtering || !collapsed.contains(&item.key);
                    if let Some(parent) = item.parent {
                        rows[i].depth = rows[parent].depth + 1;
                        rows[i].visible &= rows[parent].visible && rows[parent].expanded;
                    }
                }
            });
            items.iter().zip(rows).map(|(item, row)| {
                let key = StoredValue::new(item.key.clone());
                let label = item.key.rsplit('/').next().unwrap_or_default().to_owned();
                let action = if row.expanded { "Collapse" } else { "Expand" };
                view! {
                    <div hidden=!row.visible style=format!("--depth:{}", row.depth.min(10))>
                        <button disabled=!row.parent || filtering data-toggle=item.key.clone()
                            aria-label=format!("{action} {}", item.key) aria-expanded=row.parent.then(|| row.expanded.to_string())
                            on:click=move |_| ui.collapsed.update(|set| {
                                if !key.with_value(|v| set.remove(v)) { set.insert(key.get_value()); }
                            })>
                            {if !row.parent { "·" } else if row.expanded { "▾" } else { "▸" }}
                        </button>
                        <button data-key=item.key.clone() title=item.key.clone() aria-label=item.key.clone()
                            aria-current=move || ui.selected.with(|v| key.with_value(|k| k == v)).then_some("true")
                            on:click=move |_| choose(ui, key.get_value())>{label}</button>
                    </div>
                }
            }).collect_view()
        })
    };
    view! {
        <section class="layers">
            <h2>"Layers "<small id="layer-count">{move || layers.with(Vec::len)}</small></h2>
            <input type="search" id="layer-filter" aria-label="Filter layers" placeholder="Filter layers…" autocomplete="off"
                on:input=move |e| filter.set(event_target_value(&e).trim().to_lowercase())/>
            <div id="layers" aria-label="Layout hierarchy">{rows}</div>
        </section>
    }
}

fn selected_box(ui: Ui, frame: &Frame) -> Option<&BoxInfo> {
    ui.selected.with(|key| {
        if key.is_empty() {
            return None;
        }
        frame.boxes.iter().find(|b| b.key == *key)
    })
}

#[component]
pub(super) fn Overlay(ui: Ui) -> impl IntoView {
    let overlays = move || {
        ui.snapshot.with(|s| {
            let frame = s.frame.as_ref()?;
            let bounds = frame.bounds();
            let mut markers = Vec::new();
            let mut mark = |rect: Rect, kind: &'static str| {
                if rect.width > 0 && rect.height > 0 {
                    markers.push(view! { <span class=kind style=style(rect, bounds)></span> });
                }
            };
            if ui.damage.get() {
                match &s.damage {
                    Damage::None => {}
                    Damage::Full => mark(bounds, "damage"),
                    Damage::Regions(regions) => {
                        for &area in regions {
                            mark(area, "damage");
                        }
                    }
                }
            }
            if ui.focus_ring.get()
                && let Some(target) = s
                    .focused
                    .and_then(|i| s.node(i))
                    .and_then(|n| n.target.as_ref())
            {
                for &area in &target.regions {
                    mark(area, "focused");
                }
            }
            if let Some(item) = selected_box(ui, frame) {
                mark(item.bounds, "bounds");
                mark(item.clip, "clip");
            }
            Some(markers)
        })
    };
    view! { <div id="box-overlay" aria-hidden="true">{overlays}</div> }
}

fn details(item: &BoxInfo) -> impl IntoView + use<> {
    let insets = |v: Insets| format!("{} / {} / {} / {}", v.top, v.right, v.bottom, v.left);
    let b = item.bounds;
    [
        (
            "Bounds",
            format!("{}, {} · {} × {}", b.left, b.top, b.width, b.height),
        ),
        ("Layout", format!("{:?}", item.layout)),
        (
            "Requested",
            format!("{:?} × {:?}", item.declared[0], item.declared[1]),
        ),
        (
            "Constraints",
            serde_json::to_string(&item.constraints).unwrap_or_default(),
        ),
        ("Theme source", format!("{:?}", item.theme)),
        (
            "Visible",
            format!("{} × {}", item.clip.width, item.clip.height),
        ),
        ("Padding", insets(item.padding)),
        ("Margin", insets(item.margin)),
    ]
    .into_iter()
    .map(|(label, value)| view! { <dt>{label}</dt><dd>{value}</dd> })
    .collect_view()
}

fn semantic(node: &Node) -> impl IntoView + use<> {
    let state = node.state;
    let interaction = node.interaction;
    let mut flags = vec![
        format!("{:?}", state.availability),
        format!("{:?}", state.tone),
    ];
    for (flag, text) in [
        (state.checked, "Checked"),
        (state.expanded, "Expanded"),
        (state.selected, "Selected"),
        (interaction.hovered, "Hovered"),
        (interaction.focused, "Focused"),
        (interaction.pressed, "Pressed"),
    ] {
        if flag {
            flags.push(text.to_owned());
        }
    }
    if let Some(range) = node.range {
        flags.push(format!("{} ({}–{})", range.value, range.min, range.max));
    }
    let action = node.target.as_ref().map(|t| {
        for (flag, text) in [
            (t.focusable, "Focusable"),
            (t.primary, "Primary"),
            (t.secondary, "Secondary"),
            (t.drag, "Drag"),
        ] {
            if flag {
                flags.push(text.to_owned());
            }
        }
        flags.extend(t.shortcuts.iter().map(|k| format!("{k:?}")));
        let text = t.action.as_ref().map_or_else(
            || format!("{{\"index\": {}}}", t.index),
            |value| serde_json::to_string_pretty(value).unwrap_or_default(),
        );
        view! { <pre>{text}</pre> }
    });
    view! {
        <p>{format!("{:?} · {}", node.role, node.label)}</p>
        {node.description.clone().map(|text| view! { <p>{text}</p> })}
        <small>{flags.join(" / ")}</small>{action}
    }
}

fn budgets(frame: &Frame) -> impl IntoView + use<> {
    let b = &frame.budget;
    [("Glyphs", b.glyphs, b.max_glyphs, ""), ("Component JSON", b.bytes, b.max_bytes, " B")]
        .into_iter().map(|(label, used, limit, unit)| {
            let ratio = (used as f64 / limit.max(1) as f64).min(1.);
            let class = if ratio > 0.85 { "budget-fill high" } else if ratio > 0.6 { "budget-fill warn" } else { "budget-fill" };
            view! {
                <div class="budget">
                    <div class="budget-head"><span>{label}</span><span>{format!("{used}{unit} / {limit}{unit}")}</span></div>
                    <div class="budget-bar"><div class=class style=format!("width:{:.0}%", ratio * 100.)></div></div>
                </div>
            }
        }).collect_view()
}

#[component]
pub(super) fn Inspector(ui: Ui, layers: Memo<Vec<Layer>>) -> impl IntoView {
    let route = move || {
        let index = ui.entry.get();
        ui.info
            .with_value(|info| info.entries.get(index).and_then(|e| e.route.clone()))
    };
    let report = RwSignal::new(None::<String>);
    let mut inspected = None;
    Effect::new(move |_| {
        ui.snapshot.with(|s| {
            let key = (s.player, s.connection, s.mount, s.entry);
            if inspected != Some(key) || s.world_inspection.is_some() {
                inspected = Some(key);
                report.set(s.world_inspection.clone());
            }
        })
    });
    let downloads = ui.field(|s| &s.downloads);
    let metrics = move || {
        ui.snapshot.with(|s| {
            let f = s.frame.as_ref()?;
            let mut rows = vec![
                ("Canvas", format!("{} × {}", f.width, f.height)),
                (
                    "Actions",
                    f.semantics
                        .iter()
                        .filter(|n| n.target.is_some())
                        .count()
                        .to_string(),
                ),
                ("Mode", s.presentation.label().to_owned()),
            ];
            if let Some(planes) = &f.planes {
                rows.push(("Planes", planes.len().to_string()));
            }
            if let Some(bytes) = f.title_bytes {
                rows.push(("Title NBT", format!("{bytes} B")));
            }
            rows.extend(s.properties.iter().map(|(k, v)| (k.as_str(), v.clone())));
            Some(
                rows.into_iter()
                    .map(|(k, v)| view! { <dt>{k.to_owned()}</dt><dd>{v}</dd> })
                    .collect_view(),
            )
        })
    };
    view! {
        <aside aria-label="Inspector">
            <section>
                <h2>"Inspector"</h2>
                <code id="route" hidden=move || route().is_none()>{route}</code>
                <div hidden=move || ui.snapshot.with(|s| s.world.is_none())>
                    <p>"Ctrl-click the scene to inspect a snapshot."</p>
                    <pre id="world-inspection" style="white-space:pre-wrap;overflow-wrap:anywhere;max-height:40vh;overflow:auto">{move || report.get()}</pre>
                </div>
                <label for="inspect-box">"Layout box"</label>
                <select id="inspect-box" disabled=move || layers.with(Vec::is_empty)
                    prop:value=move || ui.selected.get() on:change=move |e| choose(ui, event_target_value(&e))>
                    <option value="">"Choose a view"</option>
                    {move || layers.with(|items| items.iter().map(|item| view! { <option value=item.key.clone()>{item.key.clone()}</option> }).collect_view())}
                </select>
                <dl id="box-details">{move || ui.snapshot.with(|s|
                    selected_box(ui, s.frame.as_ref()?).map(details))}</dl>
                <div id="semantic">{move || ui.snapshot.with(|s| {
                    let frame = s.frame.as_ref()?;
                    let item = selected_box(ui, frame)?;
                    let node = frame.semantics.iter().find(|n| n.key == item.key);
                    Some(view! { <code>{item.key.clone()}</code>{node.map(semantic)} })
                })}</div>
            </section>
            <section>
                <h2>"Frame"</h2><dl id="metrics">{metrics}</dl>
                <div id="budgets">{move || ui.snapshot.with(|s| s.frame.as_ref().map(budgets))}</div>
                <div id="downloads">{move || downloads.get().into_iter().map(|item| {
                    let label = item.label.clone();
                    view! { <button on:click=move |_| ui.send(Command::Download(item.clone(), ui.snapshot.with_untracked(|s| s.visual_revision)))>{label}</button> }
                }).collect_view()}</div>
            </section>
            <Display ui=ui/>
        </aside>
    }
}

#[component]
fn Display(ui: Ui) -> impl IntoView {
    let scheme = RwSignal::new(
        preference("scheme")
            .filter(|s| matches!(s.as_str(), "light" | "dark"))
            .unwrap_or_else(|| "auto".into()),
    );
    let contrast = RwSignal::new(preference("contrast").as_deref() == Some("1"));
    Effect::new(move |_| {
        if let Some(root) = document().document_element() {
            let _ = root.set_attribute("data-scheme", &scheme.get());
            let _ = root
                .class_list()
                .toggle_with_force("contrast", contrast.get());
            ui.palette_revision.update(|n| *n = n.wrapping_add(1));
        }
    });
    let toggle = move |id: &'static str, label: &'static str, signal: RwSignal<bool>| {
        let change = move |e| {
            let checked = event_target_checked(&e);
            signal.set(checked);
            if matches!(id, "motion" | "cutoff" | "regions" | "contrast") {
                save(id, if checked { "1" } else { "0" });
            }
            match id {
                "motion" => ui.input(Request::Motion { reduced: checked }),
                "cutoff" | "carriers" => ui.send(Command::Repaint),
                _ => {}
            }
        };
        view! {
            <label class="toggle" for=id id=(id == "cutoff").then_some("cutoff-wrap")
                hidden=move || id == "cutoff" && ui.snapshot.with(|s| s.presentation != Presentation::WorldPanel)>
                <input id=id type="checkbox" prop:checked=move || signal.get() on:change=change/>{label}
            </label>
        }
    };
    view! {
        <section class="toggles">
            <h2>"Display"</h2>
            <Show when=move ||ui.snapshot.with(|s|s.locales.len()>1)>
                <label for="client-locale">"Client language"</label>
                <select id="client-locale"
                    prop:value=move ||ui.snapshot.with(|s|s.client_locale.clone())
                    on:change=move |ev|ui.input(Request::Locale{tag:event_target_value(&ev)})>
                    {move ||ui.snapshot.with(|s|s.locales.iter().cloned().map(|tag|view!{<option value=tag>{tag.clone()}</option>}).collect_view())}
                </select>
            </Show>
            <label for="scheme">"Workbench theme"</label>
            <select id="scheme" prop:value=move || scheme.get() on:change=move |e| {
                let value = event_target_value(&e);
                save("scheme", &value);
                scheme.set(value);
            }>
                <option value="auto">"System"</option><option value="light">"Light"</option><option value="dark">"Dark"</option>
            </select>
            {toggle("contrast", "High contrast", contrast)}
            {toggle("motion", "Reduce motion", ui.motion)}
            <div hidden=move || ui.snapshot.with(|s| s.presentation != Presentation::Screen)>
                <label for="cursor-mode">"Screen cursor"</label>
                <select id="cursor-mode" on:change=move |e| {
                    use super::cursor::Mode;
                    ui.cursor_mode.set(match event_target_value(&e).as_str() {
                        "native" => Mode::Native,
                        _ => Mode::Game,
                    });
                }>
                    <option value="game">"Minecraft · 20 Hz"</option>
                    <option value="native">"System"</option>
                </select>
                <div hidden=move || ui.cursor_mode.get() == super::cursor::Mode::Native>
                    <label for="cursor-rtt">"Prediction round trip"</label>
                    <select id="cursor-rtt" disabled=move || ui.motion.get() || ui.snapshot.with(|s| s.reduced_motion) on:change=move |e| {
                        if let Ok(ms) = event_target_value(&e).parse() {
                            ui.cursor_rtt_ms.set(ms);
                        }
                    }>
                        <option value="0">"Local · 0 ms"</option>
                        <option value="32">"32 ms"</option>
                        <option value="64">"64 ms"</option>
                    </select>
                </div>
            </div>
            {toggle("damage", "Show damaged regions", ui.damage)}
            {toggle("focus-ring", "Show logical focus", ui.focus_ring)}
            {toggle("regions", "Show hit regions", ui.regions)}
            {toggle("carriers", "Show carrier cells", ui.carriers)}
            {toggle("cutoff", "MC alpha < 0.1 cutoff", ui.cutoff)}
        </section>
    }
}
