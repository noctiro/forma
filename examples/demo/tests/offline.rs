//! Check navigation and control semantics in the exported demo.
#![cfg(all(feature = "build", not(target_arch = "wasm32")))]

#[cfg(test)]
use serde_json::Value;

#[cfg(test)]
mod support;

#[test]
fn navigation_and_choices_publish_their_current_state() {
    let (mut session, home) = support::start_with(forma_demo::DemoPreview, "Forma Demo", |_| {
        forma::preview::PreviewBundle::from_atlas(&forma_demo::pack_atlas().unwrap()).unwrap()
    });
    let info: Value = serde_json::from_str(&session.info().unwrap()).unwrap();
    let entry = |id: &str| {
        info["entries"]
            .as_array()
            .unwrap()
            .iter()
            .position(|page| page["id"] == id)
            .unwrap()
    };
    let index = entry("skills");
    let skills = support::click(&mut session, &home, |n| {
        n["target"]["action"]["Open"] == index
    });
    assert_eq!(skills["entry"], index);
    for state in [home, skills] {
        assert!(state["frame"]["titleBytes"].as_u64().unwrap() <= 8192);
    }

    session.open(entry("selection")).unwrap();
    let single = support::render(&mut session);
    let assert_destinations = |state: &Value, expected| {
        for label in ["Lake", "Ridge", "Pines"] {
            let targets = nodes(state).filter(|n| n["label"] == label && !n["target"].is_null());
            assert_eq!(targets.count(), expected, "{label}");
        }
    };
    assert_destinations(&single, 1);
    assert_eq!(node(&single, "Lake")["role"], "Radio");
    let ridge = support::click(&mut session, &single, |n| n["label"] == "Ridge");
    assert_eq!(node(&ridge, "Lake")["state"]["checked"], false);
    assert_eq!(node(&ridge, "Ridge")["state"]["checked"], true);
    let multi = support::click(&mut session, &ridge, |n| n["label"] == "Multi");
    assert_destinations(&multi, 1);
    assert_eq!(node(&multi, "Multi")["role"], "Radio");
    assert_eq!(node(&multi, "Multi")["state"]["checked"], true);
    assert_eq!(node(&multi, "Lake")["role"], "Checkbox");
    let both = support::click(&mut session, &multi, |n| n["label"] == "Lake");
    for label in ["Lake", "Ridge"] {
        assert_eq!(node(&both, label)["state"]["checked"], true);
    }

    let locked = support::click(&mut session, &both, |n| n["label"] == "Off");
    assert_destinations(&locked, 0);

    session.open(entry("market")).unwrap();
    let mut market = support::render(&mut session);
    assert_eq!(node(&market, "钻石 ×6")["state"]["checked"], true);
    for label in ["钻石 ×6", "绿宝石 ×12", "苹果 ×18", "指南针 ×1"] {
        let tile = &node(&market, label)["target"]["regions"][0];
        let point = [
            tile["left"].as_i64().unwrap() as i32 + 1,
            tile["top"].as_i64().unwrap() as i32 + 1,
        ];
        let generation = serde_json::from_value(market["generation"].clone()).unwrap();
        assert!(session.hover(generation, Some(point)).unwrap().is_some());
        session.advance(50).unwrap();
        market = support::render(&mut session);
    }
    let emerald = support::click(&mut session, &market, |n| n["label"] == "绿宝石 ×12");
    for label in ["绿宝石", "绿宝石 ×12"] {
        assert_eq!(node(&emerald, label)["role"], "Radio");
        assert_eq!(node(&emerald, label)["state"]["checked"], true);
    }
    assert_eq!(node(&emerald, "钻石 ×6")["state"]["checked"], false);
    let english = support::click(&mut session, &emerald, |n| n["label"] == "English");
    assert_eq!(node(&english, "Emerald ×12")["state"]["checked"], true);

    session.open(entry("icon-editor")).unwrap();
    let editor = support::render(&mut session);
    let sky = support::click(&mut session, &editor, |n| n["key"] == "color-1");
    assert_eq!(node(&sky, "Sky")["role"], "Radio");
    assert_eq!(node(&sky, "Sky")["state"]["checked"], true);

    session.open(entry("music")).unwrap();
    let music = support::render(&mut session);
    let next = support::click(&mut session, &music, |n| n["key"] == "track-1");
    let track = nodes(&next).find(|n| n["key"] == "track-1").unwrap();
    assert_eq!(track["role"], "MenuItem");
    assert_eq!(track["state"]["selected"], true);
    assert_eq!(node(&next, "65%")["role"], "Radio");

    session.open(entry("home")).unwrap();
    let home = support::render(&mut session);
    let languages = support::click(&mut session, &home, |n| n["key"] == "language");
    let chinese = node(&languages, "中文");
    assert_eq!(chinese["role"], "Radio");
    let home = support::click(&mut session, &languages, |n| n["label"] == "中文");
    let languages = support::click(&mut session, &home, |n| n["key"] == "language");
    assert_eq!(node(&languages, "中文")["state"]["checked"], true);
    session.reduce_motion(true);
    session.reset();
    assert_eq!(support::render(&mut session)["reducedMotion"], true);
    for slot in [1, 0] {
        session.switch_player(slot).unwrap();
        assert_eq!(support::render(&mut session)["reducedMotion"], true);
    }
    let home = support::render(&mut session);
    let settings = support::click(&mut session, &home, |n| n["key"] == "open-preferences");
    let locked = nodes(&settings)
        .find(|n| n["label"] == "Reduced by workbench")
        .unwrap();
    assert_eq!(locked["state"]["checked"], true);
    assert!(locked["target"].is_null());
    session.reduce_motion(false);
    let restored = support::render(&mut session);
    assert_eq!(restored["reducedMotion"], false);
    assert_eq!(node(&restored, "Reduce motion")["state"]["checked"], false);

    session.reset();
    session.open(entry("snake")).unwrap();
    support::render(&mut session);
    assert_eq!(
        session.timing().local_deadline,
        Some(std::time::Duration::from_millis(150))
    );
    session.switch_player(1).unwrap();
    session.reduce_motion(true);
    assert_eq!(support::render(&mut session)["nextMs"], 150);
    for (ms, due) in [(100, 50), (50, 150)] {
        session.advance(ms).unwrap();
        assert_eq!(support::render(&mut session)["nextMs"], due);
    }
    session.disconnect(0).unwrap();
    assert!(support::render(&mut session)["nextMs"].is_null());
    session.open(entry("guild-form")).unwrap();
    let original = support::render(&mut session);
    session.set_client_locale("zh-CN").unwrap();
    let retained = support::render(&mut session);
    for key in ["mount", "form", "locale"] {
        assert_eq!(original[key], retained[key]);
    }
    session.open(entry("guild-form")).unwrap();
    assert_ne!(original["mount"], support::render(&mut session)["mount"]);

    session.reset();
    session.open(entry("match")).unwrap();
    let first = support::render(&mut session);
    let first_window = session.window();
    let remove = |n: &Value| n["target"]["action"]["Score"] == "RemoveNorth";
    let can_remove = |frame: &Value| nodes(frame).any(remove);
    assert!(!can_remove(&first));
    let scored = support::click(&mut session, &first, |n| {
        n["target"]["action"]["Score"] == "North"
    });
    assert!(can_remove(&scored));
    session.switch_player(1).unwrap();
    assert_eq!(support::render(&mut session)["entry"], entry("home"));
    session.open(entry("match")).unwrap();
    let second = support::render(&mut session);
    assert_ne!(first_window, session.window());
    assert!(can_remove(&second));
    session.open(entry("showroom")).unwrap();
    let showroom = support::render(&mut session);
    assert_eq!(
        nodes(&showroom).filter(|n| n["role"] == "Button").count(),
        2
    );
    session.open(entry("match")).unwrap();
    let second = support::render(&mut session);
    support::click(&mut session, &second, remove);
    session.switch_player(0).unwrap();
    let restored = support::render(&mut session);
    assert_eq!(session.window(), first_window);
    assert_eq!(restored["entry"], entry("match"));
    assert!(!can_remove(&restored));

    session.reset();
    session.open(entry("showroom")).unwrap();
    support::render(&mut session);
    session.compare(Some(1)).unwrap();
    support::render(&mut session);
    session.advance(2000).unwrap();
    support::render(&mut session);
    session.open(entry("match")).unwrap();
    let match_view = support::render(&mut session);
    let scored = support::click(&mut session, &match_view, |n| {
        n["target"]["action"]["Score"] == "North"
    });
    let reset = support::click(&mut session, &scored, remove);
    assert!(reset["peerError"].is_null(), "{}", reset["peerError"]);
    session.open(entry("showroom")).unwrap();
    let scene = support::render(&mut session);
    let rotation = &scene["world"]["objects"][3]["rotation"];
    assert!(rotation.is_array());
    assert_eq!(rotation, &scene["peer"]["world"]["objects"][3]["rotation"]);
}

#[cfg(test)]
fn nodes(state: &Value) -> impl Iterator<Item = &Value> {
    state["frame"]["semantics"].as_array().unwrap().iter()
}

#[cfg(test)]
fn node<'a>(state: &'a Value, label: &str) -> &'a Value {
    nodes(state)
        .find(|n| n["label"] == label && !n["target"].is_null())
        .unwrap_or_else(|| panic!("missing control {label}"))
}
