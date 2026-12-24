//! Project semantic state onto the flat set of controls over the canvas.
use forma_model::{Control, Role};

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct ButtonState {
    pub role: Option<&'static str>,
    pub pressed: Option<&'static str>,
    pub checked: Option<&'static str>,
    pub expanded: Option<&'static str>,
    pub current: Option<&'static str>,
}

impl ButtonState {
    pub fn new(role: Role, state: Control) -> Self {
        let flag = |on| if on { "true" } else { "false" };
        let mut button = Self::default();
        match role {
            Role::Switch | Role::Checkbox => {
                button.role = Some(if role == Role::Switch {
                    "switch"
                } else {
                    "checkbox"
                });
                button.checked = Some(flag(state.checked));
            }
            // The preview has one spatial toolbar. Its independent buttons
            // do not have the parent tablist or radiogroup of the source UI.
            Role::Toggle | Role::Radio => button.pressed = Some(flag(state.checked)),
            Role::Select => button.expanded = Some(flag(state.expanded)),
            Role::Tab => button.pressed = Some(flag(state.selected)),
            Role::MenuItem if state.selected => button.current = Some("true"),
            _ => {}
        }
        button
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_popup_controls_report_expansion() {
        for expanded in [false, true] {
            let project = |role| {
                ButtonState::new(
                    role,
                    Control {
                        expanded,
                        ..Control::default()
                    },
                )
            };
            assert_eq!(
                project(Role::Select).expanded,
                Some(if expanded { "true" } else { "false" })
            );
            assert_eq!(project(Role::Modal).expanded, None);
            assert_eq!(project(Role::Switch).expanded, None);
        }
    }

    #[test]
    fn selection_and_checked_state_do_not_leak_between_roles() {
        for selected in [false, true] {
            for checked in [false, true] {
                let state = Control {
                    selected,
                    checked,
                    ..Control::default()
                };
                let project = |role| ButtonState::new(role, state);
                let on = if checked { "true" } else { "false" };
                assert_eq!(project(Role::Button), ButtonState::default());
                assert_eq!(project(Role::Toggle).pressed, Some(on));
                assert_eq!(project(Role::Radio).pressed, Some(on));
                assert_eq!(
                    project(Role::Tab).pressed,
                    Some(if selected { "true" } else { "false" })
                );
                assert_eq!(
                    project(Role::MenuItem),
                    ButtonState {
                        current: selected.then_some("true"),
                        ..ButtonState::default()
                    }
                );
                for (role, name) in [(Role::Switch, "switch"), (Role::Checkbox, "checkbox")] {
                    assert_eq!(
                        project(role),
                        ButtonState {
                            role: Some(name),
                            checked: Some(on),
                            ..ButtonState::default()
                        }
                    );
                }
            }
        }
    }
}
