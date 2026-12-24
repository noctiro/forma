//! Exercise the component gallery and its per-player controls.
#![cfg(all(feature = "build", not(target_arch = "wasm32")))]
#[cfg(test)]
mod support;

#[cfg(test)]
use forma::{
    model::Shortcut,
    preview::{PreviewSession, Workbench},
};
#[cfg(test)]
use serde_json::{Value, json};

#[cfg(test)]
fn click(session: &mut PreviewSession<Workbench>, state: &Value, label: &str) -> Value {
    support::click(session, state, |n| n["label"] == label)
}

#[cfg(test)]
fn control<'a>(state: &'a Value, label: &str) -> &'a Value {
    state["frame"]["semantics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["label"] == label && !n["target"].is_null())
        .unwrap_or_else(|| panic!("missing action {label}"))
}

#[cfg(test)]
fn adjust_slider(session: &mut PreviewSession<Workbench>, controls: &Value) -> Value {
    let slider = control(controls, "Slider");
    assert_eq!(slider["role"], "Slider");
    assert_eq!(slider["range"], json!({"min":0,"max":100,"value":65}));
    let index = serde_json::from_value(slider["target"]["index"].clone()).unwrap();
    let generation = serde_json::from_value(controls["generation"].clone()).unwrap();
    session.focus(generation, index).unwrap();
    let next = session
        .navigate(generation, Shortcut::Right)
        .unwrap()
        .unwrap();
    let adjusted: Value = serde_json::from_str(&next).unwrap();
    assert_eq!(control(&adjusted, "Slider")["range"]["value"], 66);
    assert_eq!(adjusted["focused"], index);
    adjusted
}

#[test]
fn changing_theme_only_affects_the_current_player() {
    let (mut session, dark) = support::start();
    let day = click(&mut session, &dark, "Daylight");
    assert_ne!(day["frame"]["stream"], dark["frame"]["stream"]);
    session.switch_player(1).unwrap();
    assert_eq!(
        support::render(&mut session)["frame"]["stream"],
        dark["frame"]["stream"]
    );
    session.switch_player(0).unwrap();
    assert_ne!(
        support::render(&mut session)["frame"]["stream"],
        dark["frame"]["stream"]
    );
}

#[test]
fn values_survive_switching_between_controls_and_popup_choices() {
    use forma::prelude::DragPhase;
    let (mut session, dark) = support::start();
    let dark = click(&mut session, &dark, "Switch");
    assert_eq!(control(&dark, "Switch")["target"]["drag"], false);
    let high = support::click(&mut session, &dark, |n| n["label"] == "Large");
    let day = click(&mut session, &high, "Daylight");
    let target = &control(&day, "Switch")["target"];
    assert_eq!(target["drag"], true);
    let rect = &target["regions"][0];
    let x: i32 = serde_json::from_value(rect["left"].clone()).unwrap();
    let y: i32 = serde_json::from_value(rect["top"].clone()).unwrap();
    let start = [x + 2, y + 1];
    session.advance(500).unwrap();
    let mut switch = support::render(&mut session);
    for terminal in [DragPhase::Cancel, DragPhase::End] {
        // A capture uses its starting generation until release or cancellation.
        let generation = serde_json::from_value(switch["generation"].clone()).unwrap();
        let target = &control(&switch, "Switch")["target"];
        let index = serde_json::from_value(target["index"].clone()).unwrap();
        let mut resting = Value::Null;
        for (phase, dx) in [(DragPhase::Start, 0), (DragPhase::Move, 8), (terminal, 18)] {
            session
                .drag(generation, index, start, [start[0] + dx, start[1]], phase)
                .unwrap();
            switch = support::render(&mut session);
            let stream = &switch["frame"]["stream"];
            match phase {
                DragPhase::Start => resting = stream.clone(),
                DragPhase::Move => {
                    assert!(stream != &resting, "thumb should move before {terminal:?}")
                }
                DragPhase::Cancel | DragPhase::End => {}
            }
            assert_eq!(
                control(&switch, "Switch")["state"]["checked"],
                phase == DragPhase::End
            );
        }
        if terminal == DragPhase::Cancel {
            // Wait for the spring back before grabbing the thumb a second time.
            session.advance(500).unwrap();
            switch = support::render(&mut session);
            assert!(
                switch["frame"]["stream"] == resting,
                "cancel should restore the initial pose"
            );
        }
    }
    let material = click(&mut session, &switch, "Material");
    assert_eq!(control(&material, "Switch")["target"]["drag"], true);
    assert_eq!(control(&material, "Large")["state"]["checked"], true);
    let glass = click(&mut session, &material, "Liquid Glass");
    assert_eq!(control(&glass, "Switch")["state"]["checked"], true);
    assert_eq!(control(&glass, "Switch")["target"]["drag"], true);
    assert_eq!(control(&glass, "Large")["role"], "Select");
    let menu = support::click(&mut session, &glass, |n| n["role"] == "Select");
    let medium = support::click(&mut session, &menu, |n| n["label"] == "Medium");
    let dark = click(&mut session, &medium, "Forma");
    assert_eq!(control(&dark, "Medium")["state"]["checked"], true);
    assert_eq!(control(&dark, "Switch")["state"]["checked"], true);
}

fn assert_dense_edge(rgba: &[u8], name: &str) {
    let (pixels, _) = rgba.as_chunks::<4>();
    assert!(
        pixels
            .chunks_exact(usize::from(forma::model::DENSITY))
            .any(|samples| samples.iter().any(|p| p[0].abs_diff(samples[0][0]) > 16)),
        "{name} edge lost its high-density coverage"
    );
}

#[test]
fn handles_reveal_the_track_only_while_pressed_and_transparency_is_enabled() {
    let (mut session, initial) = support::start();
    let mut state = support::click(&mut session, &initial, |n| n["label"] == "Liquid Glass");
    for preference in [None, Some("High contrast"), Some("Reduce transparency")] {
        if let Some(name) = preference {
            state = support::click(&mut session, &state, |n| n["label"] == name);
        }
        for name in ["Reduce motion", "Slider"] {
            session.advance(400).unwrap();
            state = support::render(&mut session);
            let target = &control(&state, name)["target"];
            let region = &target["regions"][0];
            let [x, y, w, h] = ["left", "top", "width", "height"]
                .map(|k| serde_json::from_value(region[k].clone()).unwrap());
            if name == "Slider" && preference.is_none() {
                // Above the rail, the curved handle must retain distinct samples
                // within a logical pixel after the atlas has been compiled.
                let band = session.pixels(x, y + h / 2 - 9, w, 1).unwrap();
                assert_dense_edge(&band, "slider");
            }
            let white = |session: &PreviewSession<Workbench>| {
                session
                    .pixels(x, y, w, h)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|pixel| pixel[..3].iter().all(|&v| v > 245))
                    .count()
            };
            let index = serde_json::from_value(target["index"].clone()).unwrap();
            let before = white(&session);
            for pressed in [Some(index), None] {
                let generation = serde_json::from_value(state["generation"].clone()).unwrap();
                session.set_pressed(generation, pressed).unwrap();
                session.advance(400).unwrap();
                state = support::render(&mut session);
                let after = white(&session);
                if pressed.is_some() && preference.is_none() {
                    assert!(
                        after + 1000 < before,
                        "{name} still opaque: {before} to {after}"
                    );
                } else {
                    assert_eq!(before, after, "{name}, {preference:?}");
                }
            }
        }
        if let Some(name) = preference {
            state = support::click(&mut session, &state, |n| n["label"] == name);
        }
    }
}

#[test]
fn material_handles_change_shape_without_moving_the_hit_region() {
    let (mut session, initial) = support::start();
    click(&mut session, &initial, "Material");
    session.advance(500).unwrap();
    let mut state = support::render(&mut session);
    for name in ["Switch", "Slider"] {
        let target = &control(&state, name)["target"];
        let region = target["regions"][0].clone();
        let [x, y, width] =
            ["left", "top", "width"].map(|k| serde_json::from_value(region[k].clone()).unwrap());
        // Sample through the switch center and above the slider's rail.
        // A growing white thumb and a narrowing purple handle both reduce ink.
        let (offset, span) = if name == "Switch" {
            (16, 52)
        } else {
            (10, width)
        };
        let ink = |session: &PreviewSession<Workbench>| {
            session
                .pixels(x, y + offset, span, 1)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[1] < 150)
                .count()
        };
        let index = serde_json::from_value(target["index"].clone()).unwrap();
        let before = ink(&session);
        for pressed in [Some(index), None] {
            let generation = serde_json::from_value(state["generation"].clone()).unwrap();
            session.set_pressed(generation, pressed).unwrap();
            session.advance(400).unwrap();
            state = support::render(&mut session);
            assert_eq!(control(&state, name)["target"]["regions"][0], region);
            let after = ink(&session);
            if pressed.is_some() {
                assert!(
                    after < before,
                    "{name} ink changed from {before} to {after}"
                );
            } else {
                assert_eq!(after, before, "{name} did not return to rest");
            }
        }
    }
}

#[test]
fn gallery_pages_share_live_controls_and_keep_player_values() {
    let (mut session, initial) = support::start();
    let mut state = adjust_slider(&mut session, &initial);
    for design in ["Material", "Daylight", "Liquid Glass", "Forma"] {
        state = click(&mut session, &state, design);
        assert_eq!(control(&state, design)["state"]["checked"], true);
        assert_eq!(control(&state, "Slider")["range"]["value"], 66);
        state = click(&mut session, &state, "Collections");
        state = click(&mut session, &state, "Two");
        assert_eq!(control(&state, "Two")["state"]["selected"], true);
        state = click(&mut session, &state, "Feedback");
        assert_eq!(control(&state, "Progress value")["range"]["value"], 66);
        state = click(&mut session, &state, "Toast");
        state = click(&mut session, &state, "Open dialog");
        state = click(&mut session, &state, "Cancel");
        state = click(&mut session, &state, "Controls");
        assert!(state["frame"]["stream"]["downsample"].is_null());
    }
    let reset = click(&mut session, &state, "Reset");
    assert_eq!(control(&reset, "Slider")["range"]["value"], 65);
}

#[test]
fn glass_respects_transparency_and_contrast() {
    let (mut session, initial) = support::start();
    let mut state = click(&mut session, &initial, "Liquid Glass");
    for setting in ["Reduce transparency", "High contrast"] {
        for solid in [true, false] {
            click(&mut session, &state, setting);
            session.advance(500).unwrap();
            state = support::render(&mut session);
            assert_eq!(control(&state, setting)["state"]["checked"], solid);
            assert_eq!(session.pixels(0, 0, 1, 1).unwrap()[3] == 255, solid);
        }
    }
}

#[test]
fn focused_glass_buttons_stay_interactive_through_transitions() {
    let (mut session, initial) = support::start();
    click(&mut session, &initial, "Liquid Glass");
    for label in ["Toggle", "Feedback", "Toast", "Controls"] {
        session.advance(500).unwrap();
        let mut state = support::render(&mut session);
        let target = &control(&state, label)["target"];
        let rect = &target["regions"][0];
        let point = [
            rect["left"].as_i64().unwrap() as i32 + 12,
            rect["top"].as_i64().unwrap() as i32 + 12,
        ];
        let index = serde_json::from_value(target["index"].clone()).unwrap();
        let generation = serde_json::from_value(state["generation"].clone()).unwrap();
        session.hover(generation, Some(point)).unwrap();
        session.focus(generation, index).unwrap();
        session.set_pressed(generation, Some(index)).unwrap();
        session.set_pressed(generation, None).unwrap();
        state = click(&mut session, &state, label);
        for elapsed in [0, 40, 60, 120, 160] {
            if elapsed > 0 {
                session.advance(elapsed).unwrap();
                state = support::render(&mut session);
            }
            assert!(state["frame"]["stream"]["downsample"].is_null(), "{label}");
        }
    }
}
