//! The gallery uses one set of declarations for every design.
use crate::model::{Msg, Page, State, System};
use forma::prelude::*;

type Sample = View<'static, Msg>;

fn heading(title: &'static str, size: u16) -> Sample {
    text(title).typography(Typography {
        font: Font::baked(),
        size,
        weight: 700,
        line_height: size + 6,
        ..Default::default()
    })
}

fn card(ui: Ui<impl Design>, title: &'static str, body: Sample) -> Sample {
    // Keep rounded surfaces within the renderer's 256 px edge-glyph limit.
    column([
        heading(title, 18),
        ui.card(body.width(236)).padding(20).size(276, 252),
    ])
    .gap(12)
    .width(276)
}

fn ellipsis() -> Sample {
    use forma::model::{Fill, Path, VectorGraphic};
    use std::sync::{Arc, LazyLock};
    static DOTS: LazyLock<Arc<VectorGraphic>> = LazyLock::new(|| {
        let mut icon = VectorGraphic::new(20., 20.);
        for x in [3., 10., 17.] {
            icon.fill(Arc::new(Path::circle(x, 10., 1.8)), Fill::solid(0xffffff));
        }
        Arc::new(icon)
    });
    View::compose(|ctx| {
        let icon = ImageSpec::new(Arc::clone(&DOTS)).tint(ctx.foreground.resolve(ctx.theme));
        Ok(ctx.node().paint(icon.paint()))
    })
}

fn inputs(ui: Ui<impl Design>, s: State) -> [Sample; 3] {
    let buttons = column([
        ui.button("Primary", Msg::Dialog(true)).primary(),
        row([
            ui.button("Secondary", Msg::Dialog(true)).grow(1),
            ui.icon_button(ellipsis(), "More", Msg::Dialog(true))
                .tooltip(ui.tooltip(text("More"))),
        ])
        .align(Align::Center)
        .gap(8),
        ui.button("Danger", Msg::Dialog(true)).tone(Tone::Danger),
        ui.toggle_button("Toggle", s.toggle, Msg::Toggle),
        ui.button("Disabled", Msg::Dialog(true)).enabled(false),
    ])
    .height(212)
    .justify(Align::SpaceBetween);

    let values = column([
        ui.switch("Switch", s.switch, Msg::Switch).key("switch"),
        ui.checkbox("Checkbox", s.checked, Msg::Checked),
        column([
            text("Slider").foreground(Color::Muted),
            ui.slider(0..=100, s.level, Msg::Level)
                .label("Slider")
                .width(232),
        ])
        .gap(4),
        row([
            text("Stepper").foreground(Color::Muted),
            spacer(),
            ui.stepper(0..=9, s.count, Msg::Count),
        ])
        .align(Align::Center)
        .width(236),
    ])
    .height(212)
    .justify(Align::SpaceBetween);

    let choices = column([
        ui.radio_group(
            [(0, text("Option A")), (1, text("Option B"))],
            s.radio,
            Msg::Radio,
        ),
        text("Picker").foreground(Color::Muted),
        ui.picker(
            [(0, "Small"), (1, "Medium"), (2, "Large")],
            s.choice,
            Msg::Choice,
        )
        .key("picker"),
    ])
    .gap(12);

    [
        card(ui, "Buttons", buttons),
        card(ui, "Inputs", values),
        card(ui, "Selection", choices),
    ]
}

fn collections(ui: Ui<impl Design>, s: State) -> [Sample; 3] {
    let rows = [
        "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight",
    ];
    let items = rows
        .into_iter()
        .zip(0u8..)
        .map(|(name, id)| (id, text(name)));
    let list = View::compose(move |ctx| {
        let viewport = ctx.id.child("list");
        ctx.compose(
            row([
                ui.scroll_view(
                    ScrollAxis::Vertical,
                    ui.choice_list(items, s.item, Msg::Item),
                )
                .width(Size::Fr(1))
                .key("list"),
                ui.scroll_bar(&viewport, Axis::Vertical),
            ])
            .size(236, 212)
            .gap(6),
        )
    });
    let details = column([
        ui.accordion(
            "Accordion",
            s.expanded,
            ui.list([text("First item"), ui.divider(), text("Second item")])
                .gap(10),
            Msg::Expand,
        ),
        row([text("Badge"), ui.badge("3")])
            .align(Align::Center)
            .gap(10),
    ])
    .gap(16);
    let table = ui
        .table(
            [Size::Px(130), Size::Px(90)],
            [
                text("Size").text_style(TextStyle::Label),
                text("Value").text_style(TextStyle::Label),
                ui.divider(),
                ui.divider(),
                text("Small"),
                text("8"),
                text("Medium"),
                text("16"),
                text("Large"),
                text("24"),
            ],
        )
        .gap(Gap { column: 0, row: 16 });
    [
        card(ui, "Scroll view", list),
        card(ui, "Disclosure", details),
        card(ui, "Table", table),
    ]
}

// Keep the gallery's inline toast and modal within the HUD budget during
// presentation. Switch tracking, tab motion and progress remain animated.
fn immediate_overlay(theme: Theme) -> Theme {
    theme.with_motion_for(MotionRole::Presentation, Motion::immediate())
}

fn feedback(ui: Ui<impl Design>, s: State) -> [Sample; 3] {
    let progress = Progress::ratio(s.level, 100);
    let indicators = column([
        ui.progress_ring(progress).size(40, 40),
        ui.progress_bar(progress).width(230),
        ui.slider(0..=100, s.level, Msg::Level)
            .label("Progress value")
            .width(230),
        ui.loading("Loading"),
    ])
    .gap(16);
    // These samples live in the card. A real notification sits above dialogs.
    let inline = |view: Sample| view.style(|style| style.z_layer = None);
    let messages = column(
        [
            ui.alert(text("Information")),
            ui.alert(text("Warning")).tone(Tone::Warning),
            ui.alert(text("Error")).tone(Tone::Danger),
            ui.alert(text("Success")).tone(Tone::Success),
        ]
        .map(inline),
    )
    .gap(12);
    let overlays = column(
        [
            ui.button("Open dialog", Msg::Dialog(true)).primary(),
            text("Hover for tooltip")
                .foreground(Color::Muted)
                .label("Hover for tooltip")
                .tooltip(ui.tooltip(text("Tooltip"))),
            ui.toggle_button("Toast", s.notice, Msg::Notice),
        ]
        .into_iter()
        .chain(
            s.notice
                .then(|| inline(ui.toast("Notification").theme_with(immediate_overlay))),
        ),
    )
    .gap(12);
    [
        card(ui, "Progress", indicators),
        card(ui, "Alerts", messages),
        card(ui, "Overlays", overlays),
    ]
}

fn dialog(ui: Ui<impl Design>) -> Sample {
    ui.dialog(
        "Dialog",
        "A modal with two actions.",
        [
            ui.button("Cancel", Msg::Dialog(false)),
            ui.button("Confirm", Msg::Dialog(false))
                .primary()
                .autofocus(),
        ],
    )
    .on_page_shortcut(Shortcut::Escape, Msg::Dialog(false))
    .theme_with(immediate_overlay)
}

pub fn view(ui: Ui<impl Design>, state: State) -> Sample {
    let systems = [
        System::Forma,
        System::Daylight,
        System::Material,
        System::Glass,
    ]
    .map(|system| (system, text(system.name())));
    let header = row([
        heading("Components", 26),
        spacer(),
        ui.segmented_control(systems, state.system, Msg::System)
            .key("design")
            .label("Design system"),
    ])
    .width(860)
    .height(44)
    .align(Align::Center);

    let pages = [
        (Page::Controls, "Controls"),
        (Page::Collections, "Collections"),
        (Page::Feedback, "Feedback"),
    ]
    .map(|(page, name)| {
        let title = stack([text(name)])
            .width(98)
            .align(Align::Center)
            .justify(Align::Center)
            .label(name);
        (page, title)
    });
    let tabs = ui.tabs(pages, state.page, Msg::Page).key("pages");
    let cards = match state.page {
        Page::Controls => inputs(ui, state),
        Page::Collections => collections(ui, state),
        Page::Feedback => feedback(ui, state),
    };
    let variant = match state.system {
        System::Material => Some(ui.switch("Dark theme", state.dark, Msg::Dark)),
        System::Glass => Some(ui.switch("Reduce transparency", state.opaque, Msg::Opaque)),
        _ => None,
    };
    let tools = row([
        ui.switch("Reduce motion", state.reduced, Msg::Reduced),
        ui.switch("High contrast", state.contrast, Msg::Contrast),
    ]
    .into_iter()
    .chain(variant)
    .chain([spacer(), ui.button("Reset", Msg::Reset)]))
    .align(Align::Center)
    .gap(24)
    .width(860)
    .height(40);

    let body = column([
        header,
        row([tabs]).height(48).align(Align::Center),
        row(cards).gap(16).key(state.page),
        tools,
    ])
    .gap(14)
    .size(860, 466)
    .at(50, 37);

    View::compose(move |ctx| {
        let panel = if ctx.style::<crate::glass::Translucent>().0
            && !ctx.theme.accessibility().high_contrast
        {
            crate::glass::panel()
        } else {
            stack([]).size(960, 540).background(Color::Background)
        };
        ctx.compose(
            stack(
                [panel, body]
                    .into_iter()
                    .chain(state.dialog.then(|| dialog(ui))),
            )
            .size(960, 540),
        )
    })
}
