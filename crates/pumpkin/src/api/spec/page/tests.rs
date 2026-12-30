use super::*;
use crate::{PageId, State, schedule::Task};
use std::time::Instant;

const KEY: Key = Key::Page(PageId(1));

#[test]
fn each_configuration_reaches_the_runtime_without_losing_its_budget() {
    let budget = RenderBudget {
        glyphs: 310,
        component_bytes: 8192,
    };
    let inbox = Arc::new(Inbox::default());
    let canvas: Page = Page::screen(PassiveNode::new("page"))
        .post_effects([forma_model::PostEffectId::new("demo:glass")])
        .motion(forma_model::MotionSettings {
            focus_ms: 0,
            ..Default::default()
        })
        .budget(budget)
        .into();
    let (surface, _) = canvas.prepare(KEY, &inbox).unwrap();
    let Surface::Screen {
        motion,
        budget: actual,
        post_effects,
        ..
    } = surface
    else {
        panic!("expected canvas")
    };
    assert_eq!(post_effects.as_slice()[0].as_str(), "demo:glass");
    assert_eq!(motion.focus_ms, 0);
    assert!(!motion.reduced);
    assert_eq!(actual, budget);

    for page in [
        Page::native_dialog(
            forma_model::NativeDialogMode::Snapshot,
            PassiveNode::new("page"),
        )
        .budget(budget)
        .size(400, 200),
        Page::native_dialog(
            forma_model::NativeDialogMode::Snapshot,
            PassiveNode::new("page"),
        )
        .size(400, 200)
        .budget(budget),
    ] {
        let (surface, _) = Page::from(page).prepare(KEY, &inbox).unwrap();
        let Surface::NativeDialog { profile, mode } = surface else {
            panic!("expected dialog")
        };
        assert_eq!(
            profile,
            Profile {
                budget,
                ..Profile::new(400, 200)
            }
        );
        assert!(matches!(mode, forma_model::NativeDialogMode::Snapshot));
    }
}

#[test]
fn a_passive_page_can_gain_and_release_actions_on_later_reads() {
    let inbox = Arc::new(Inbox::default());
    let choice = State::new(None::<u8>);
    let page = Page::screen(choice.bind(|choice| match choice {
        Some(id) => Node::new("choice").on_click(*id),
        None => Node::new("choice"),
    }))
    .on_action(|_, _| Ok(()));
    let (_, feed) = page.prepare(KEY, &inbox).unwrap();
    assert!(feed.initial.actions.is_none());
    let reader = feed.reader.as_ref().unwrap();
    for next in [Some(7), None, Some(9)] {
        assert!(choice.set(next));
        assert_eq!(inbox.due(Instant::now()), [(KEY, Task::Render)]);
        let doc = reader.read().0.unwrap();
        let actions = doc
            .actions
            .as_ref()
            .map(|table| table.values().downcast_ref::<Vec<u8>>().unwrap().as_slice());
        assert_eq!(actions, next.as_ref().map(std::slice::from_ref));
    }
}

#[test]
fn bound_content_drives_one_read_after_multiple_writes_and_unsubscribes_on_drop() {
    let inbox = Arc::new(Inbox::default());
    let state = State::new(1_u8);
    let page = |count: &u8| {
        Node::text("close", count.to_string())
            .font(forma_model::Font::Native)
            .on_click(*count)
    };
    let untimed = Page::native_dialog(forma_model::NativeDialogMode::Snapshot, state.bind(page))
        .on_action(|_, _| Ok(()));
    assert!(matches!(
        untimed.prepare(KEY, &inbox),
        Err(Error::InvalidInput(_))
    ));
    let dialog = Page::native_dialog(
        forma_model::NativeDialogMode::Live {
            exit: forma_model::NodeId::from_path("close"),
        },
        state.bind(page),
    )
    .on_action(|_, _| Ok(()));
    let (surface, feed) = dialog.prepare(KEY, &inbox).unwrap();
    assert!(
        matches!(surface, Surface::NativeDialog { mode: forma_model::NativeDialogMode::Live {exit: ref key}, .. } if key.as_str() == "close")
    );
    assert_eq!(feed.initial.view.semantic_label().as_deref(), Some("1"));
    state.set(2);
    state.set(3);
    assert!(matches!(
        inbox.due(Instant::now()).as_slice(),
        [(KEY, Task::Render)]
    ));
    let updated = feed.reader.as_ref().unwrap().read().0.unwrap();
    assert_eq!(updated.view.semantic_label().as_deref(), Some("3"));
    assert_eq!(
        updated.actions.unwrap().values().downcast_ref::<Vec<u8>>(),
        Some(&vec![3])
    );
    drop(feed);
    state.set(4);
    assert!(inbox.due(Instant::now()).is_empty());
}

#[test]
fn native_and_mapped_forms_register_the_expected_actions() {
    let form = NativeForm::new("Audio").toggle("mute", "Mute", false);
    let inbox = Arc::new(Inbox::default());
    let native: Page<FormAction> = Page::native_form(form.clone())
        .unwrap()
        .on_submit(|_, _| Ok(()))
        .on_cancel(|_| Ok(()))
        .into();
    let (surface, feed) = native.prepare(KEY, &inbox).unwrap();
    assert!(matches!(surface, Surface::NativeForm(_)));
    assert_eq!(
        feed.initial
            .actions
            .unwrap()
            .values()
            .downcast_ref::<Vec<FormAction>>(),
        Some(&vec![FormAction::Submit, FormAction::Cancel])
    );
    let mapped = Page::native_form_actions(form, "save", "back")
        .unwrap()
        .on_action(|_, _| Ok(()));
    let (_, feed) = mapped.prepare(KEY, &inbox).unwrap();
    assert_eq!(
        feed.initial
            .actions
            .unwrap()
            .values()
            .downcast_ref::<Vec<&str>>(),
        Some(&vec!["save", "back"])
    );
}
