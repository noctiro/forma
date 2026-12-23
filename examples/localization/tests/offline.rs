//! Check localized controls and plural forms in a preview session.
#![cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod support;

#[test]
fn party_labels_follow_the_count_and_language_preference() {
    let (mut session, en) =
        support::start(forma_localization::workbench().unwrap(), "Localization");
    assert_eq!(en["direction"], "ltr");
    session.set_client_locale("ar_eg").unwrap();
    let mut state = support::render(&mut session);
    assert_eq!(state["direction"], "rtl");
    for label in ["مستكشفان", "مستكشف واحد", "لا يوجد مستكشفون"] {
        state = support::click(&mut session, &state, |n| n["label"] == "إزالة");
        assert!(
            state["frame"]["semantics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["label"] == label)
        );
    }
    state = support::click(&mut session, &state, |n| n["label"] == "دعوة");
    state = support::click(&mut session, &state, |n| n["label"] == "English");
    assert_eq!(state["direction"], "ltr");
    state = support::click(&mut session, &state, |n| n["label"] == "Follow client");
    assert_eq!(state["direction"], "rtl");
    session.open(1).unwrap();
    session.render().unwrap();
}

#[test]
fn both_observers_can_open_the_shared_board_after_localized_updates() {
    let (mut session, _) = support::start(forma_localization::workbench().unwrap(), "Localization");
    session.open(1).unwrap();
    let state = support::render(&mut session);
    let _ = support::click(&mut session, &state, |n| n["label"] == "Invite");
    session.set_client_locale("ar-EG").unwrap();
    let state = support::render(&mut session);
    let _ = support::click(&mut session, &state, |n| n["label"] == "دعوة");
    session.switch_player(1).unwrap();
    support::render(&mut session);
    session.open(1).unwrap();
    let english = support::render(&mut session);
    assert_eq!(english["direction"], "ltr");
    let english = support::click(&mut session, &english, |n| n["label"] == "Invite");
    assert!(
        english["frame"]["semantics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["label"] == "6 explorers")
    );
    session.switch_player(0).unwrap();
    assert_eq!(support::render(&mut session)["direction"], "rtl");
}

#[test]
fn direct_world_uses_each_observers_catalog_and_theme() {
    use forma::{prelude::*, preview::Workbench};
    use std::sync::{Arc, Mutex};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let app = Workbench::new("Board")
        .players(2)
        .localization(&forma_localization::strings::CATALOG)
        .theme_for_viewer(|v| {
            if v.player.0 == 1 {
                Theme::dark()
            } else {
                Theme::light()
            }
        })
        .world(
            "board",
            "Board",
            move |_| {
                let record = Arc::clone(&record);
                world::panel(View::compose(move |ctx| {
                    record.lock().unwrap().push((
                        ctx.i18n.tag(),
                        ctx.theme.palette() == Theme::light().palette(),
                    ));
                    Ok(ctx.node().size(80, 40))
                }))
            },
            |_, _: ()| Ok(()),
        );
    let (mut session, _) = support::start(app, "Board");
    seen.lock().unwrap().clear();
    session.set_client_locale("ar-EG").unwrap();
    support::render(&mut session);
    assert_eq!(seen.lock().unwrap().last(), Some(&("ar-EG", false)));
    session.switch_player(1).unwrap();
    support::render(&mut session);
    assert_eq!(seen.lock().unwrap().last(), Some(&("en-US", true)));
}
