mod payload;

use crate::runtime::{ActivePage, PageState};
use crate::{Connection, Error, Interaction, PageId, Runtime};
use forma::projection::TargetId;
use forma_model::Input;
pub(super) use payload::{dialog_list, revision_list};
use pumpkin::entity::player::Player;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_protocol::{
    IdOr,
    java::client::{
        dialog::DialogNBT,
        play::{CPlayClearDialog, CPlayShowDialog},
    },
};
use std::sync::Arc;

const ACTION_PREFIX: &str = "forma:menu/";

impl PageId {
    pub(super) fn dialog_action(self, index: usize) -> String {
        format!("{ACTION_PREFIX}{}/{index}", self.0)
    }
}

struct DialogClick<'event> {
    id: PageId,
    revision: Option<u64>,
    index: usize,
    payload: Option<&'event [u8]>,
}

impl<'event> DialogClick<'event> {
    fn from_action(action: &str, payload: Option<&'event [u8]>) -> Option<Self> {
        let (action, revision) = match action.split_once("/r") {
            Some((base, revision)) if revision.bytes().all(|byte| byte.is_ascii_digit()) => {
                (base, Some(revision.parse().ok()?))
            }
            _ => (action, None),
        };
        let (id, index) = click_id(action)?;
        if !matches!(payload, None | Some([pumpkin_nbt::COMPOUND_ID, _, ..])) {
            return None;
        }
        Some(Self {
            id,
            index,
            payload,
            revision,
        })
    }

    fn resolve<Action: Clone>(&self, frame: &ActivePage<Action>) -> Result<(Action, Input), Error> {
        if frame.id != self.id {
            return Err(Error::Expired);
        }
        match &frame.state {
            PageState::NativeDialog(actions)
                if self.payload.is_none() && self.revision.is_none() =>
            {
                Ok((
                    actions
                        .get(&TargetId(self.index))
                        .ok_or(Error::Expired)?
                        .clone(),
                    Input::Confirm,
                ))
            }
            PageState::LiveNativeDialog(dialog) if self.payload.is_none() => {
                if self.revision != Some(dialog.revision.interaction)
                    || dialog.frame.exit() == Some(TargetId(self.index))
                {
                    return Err(Error::Expired);
                }
                Ok((
                    dialog
                        .frame
                        .action(self.index)
                        .ok_or(Error::Expired)?
                        .clone(),
                    Input::Confirm,
                ))
            }
            PageState::NativeForm(input) if self.revision.is_none() => input
                .response(self.index, self.payload)
                .map(|(action, values)| (action, Input::form(values))),
            _ => Err(Error::Expired),
        }
    }
}

fn click_id(value: &str) -> Option<(PageId, usize)> {
    let (frame, target) = value.strip_prefix(ACTION_PREFIX)?.split_once('/')?;
    if !frame
        .bytes()
        .chain(target.bytes())
        .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    Some((PageId(frame.parse().ok()?), target.parse().ok()?))
}

pub(super) fn clear(player: &Player) -> Result<(), Error> {
    crate::send_packet(player, &CPlayClearDialog::new())
}

pub(super) fn send(player: &Player, dialog: &NbtCompound) -> Result<(), Error> {
    let packet = CPlayShowDialog::new(IdOr::Value(DialogNBT::from_nbt(dialog)));
    crate::send_packet(player, &packet)
}

impl Runtime {
    pub(super) fn route_dialog(
        &self,
        player: &Arc<Player>,
        cancelled: &mut bool,
        action_id: &str,
        payload: Option<&[u8]>,
    ) -> Result<(), Error> {
        let Some(action) = action_id.strip_prefix(ACTION_PREFIX) else {
            return Ok(());
        };
        let user = Connection::of(player)?;
        if let Some(raw) = action.strip_suffix("/exit") {
            if payload.is_some() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Error::Expired);
            }
            let id = PageId(raw.parse().map_err(|_| Error::Expired)?);
            let result = self.retire(player, crate::runtime::Close::Exit(id));
            if !matches!(result, Err(Error::Expired)) {
                *cancelled = true;
            }
            return result;
        }
        let click = DialogClick::from_action(action_id, payload).ok_or(Error::Expired)?;
        let response = self.pages.with_frame(user, |frame| {
            let revision = match &frame.state {
                PageState::LiveNativeDialog(dialog) => dialog.revision,
                _ => crate::Revision::default(),
            };
            Ok((click.resolve(frame)?, revision))
        });
        if !matches!(response, Err(Error::Expired)) {
            *cancelled = true;
        }
        let ((action, input), revision) = response?;
        self.dispatch(Interaction {
            player: Arc::downgrade(player),
            key: crate::Key::Page(click.id),
            generation: revision.interaction,
            event: crate::InteractionEvent::Action { input, action },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FormDialog, Revision, prelude::*};
    use forma_model::{Node, Style};
    use forma_render::LINE_HEIGHT;
    use forma_render::{Atlas, Engine, NativeDialogFrame, NativeDialogSpec};
    use pumpkin_protocol::ClientPacket;
    use pumpkin_util::version::JavaMinecraftVersion;

    #[test]
    fn timed_exit_stays_on_canvas_and_ordinary_clicks_follow_interaction_revision() {
        let control = |key, left, action| {
            Node::new(key)
                .styled(Style {
                    position: Position::Fixed(left, 0),
                    width: Size::Px(48),
                    height: Size::Px(24),
                    ..Default::default()
                })
                .bg_rgb(0x123456)
                .on_click(action)
        };
        let view = Node::new("page")
            .child(control("exit", 0, 99_u8).at_width(40, control("expanded", 0, 1)))
            .child(control("toggle", 64, 2));
        let menu = NativeDialogFrame::compile(
            &Engine::default(),
            &mut Atlas::default(),
            NativeDialogSpec::new(
                forma_model::NativeDialogMode::Live {
                    exit: forma_model::NodeId::from_path("exit"),
                },
                view,
            ),
        )
        .unwrap();
        let id = PageId(17);
        let dialog = revision_list(&menu, id, 3);
        assert_eq!(dialog.get_bool("can_close_with_escape"), Some(false));
        assert!(dialog.get_compound("exit_action").is_none());
        let body = dialog.get_list("body").unwrap()[0]
            .extract_compound()
            .unwrap();
        let ids: Vec<_> = body
            .get_compound("contents")
            .unwrap()
            .get_list("extra")
            .unwrap()
            .iter()
            .filter_map(|tag| {
                tag.extract_compound()?
                    .get_compound("click_event")?
                    .get_string("id")
            })
            .collect();
        assert_eq!(ids, ["forma:menu/17/exit", "forma:menu/17/1/r3"]);
        let mut active = crate::runtime::LiveNativeDialog::new(
            std::sync::Arc::new(menu),
            std::sync::Weak::new(),
        );
        active.revision = Revision {
            visual: 8,
            interaction: 3,
        };
        let frame = ActivePage {
            id,
            state: PageState::LiveNativeDialog(Box::new(active)),
        };
        assert_eq!(
            DialogClick::from_action(ids[1], None)
                .unwrap()
                .resolve(&frame)
                .unwrap(),
            (2, Input::Confirm)
        );
        for stale in [
            "forma:menu/17/1",
            "forma:menu/17/1/r2",
            "forma:menu/17/0/r3",
            "forma:menu/17/2/r3",
        ] {
            assert!(matches!(
                DialogClick::from_action(stale, None)
                    .unwrap()
                    .resolve(&frame),
                Err(Error::Expired)
            ));
        }
    }

    #[test]
    fn static_click_resolves_only_the_active_binding() {
        let view = Node::new("test")
            .size(360, 30)
            .on_click(99)
            .at_width(300, Node::new("wide").bg_rgb(0x123456).on_click(42));
        let menu =
            NativeDialogFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
        assert!(menu.hotspots().len() > 1);
        let actions = menu.into_actions();
        assert_eq!(actions.len(), 1);
        let mut frame = ActivePage {
            id: PageId(17),
            state: PageState::NativeDialog(actions),
        };
        let action = frame.id.dialog_action(0);
        let click = DialogClick::from_action(&action, None).unwrap();
        assert_eq!(
            click.resolve(&frame).unwrap(),
            (42, forma_model::Input::Confirm)
        );
        let missing = DialogClick::from_action(&frame.id.dialog_action(1), None).unwrap();
        assert!(matches!(missing.resolve(&frame), Err(Error::Expired)));
        let unexpected = DialogClick::from_action(&action, Some(b"\x0a\x00")).unwrap();
        assert!(matches!(unexpected.resolve(&frame), Err(Error::Expired)));
        frame.id = PageId(18);
        assert!(matches!(click.resolve(&frame), Err(Error::Expired)));
    }

    #[test]
    fn input_accepts_a_compound_for_submit_and_no_data_for_cancel() {
        let frame = ActivePage {
            id: PageId(17),
            state: PageState::NativeForm(
                FormDialog::new(
                    NativeForm::new("Name").text("value", "Value", "", 140),
                    10,
                    11,
                )
                .unwrap(),
            ),
        };
        let cancel = DialogClick::from_action(&frame.id.dialog_action(1), None).unwrap();
        assert_eq!(cancel.resolve(&frame).unwrap(), (11, Input::Cancel));
        let action = frame.id.dialog_action(0);
        let payload = b"\x0a\x08\x00\x05value\x00\x02go\x00";
        let submit = DialogClick::from_action(&action, Some(payload)).unwrap();
        let (act, values) = submit.resolve(&frame).unwrap();
        assert_eq!(act, 10);
        assert_eq!(values.values().unwrap().text("value").unwrap(), "go");
        assert!(DialogClick::from_action(&action, Some(b"\x08\x00\x02go")).is_none());
        assert!(DialogClick::from_action(&action, Some(b"\x0a")).is_none());
    }

    #[test]
    fn only_menu_ids_and_known_targets_are_parsed() {
        assert_eq!(click_id("forma:menu/15/4"), Some((PageId(15), 4)));
        for other in [
            "forma:menu/21/close",
            "forma:menu/1/+2",
            "other:menu/1/2",
            "forma:menu/1",
            "forma:menu/x/1",
            "forma:menu/1/2/3",
            "forma:menu/1/-1",
        ] {
            assert!(DialogClick::from_action(other, None).is_none());
        }
    }

    #[test]
    fn inline_list_carries_the_font_and_current_action_only_on_hit_glyphs() {
        let mut atlas = Atlas::default();
        let view = Node::new("test").bg_rgb(0x123456).on_click(42);
        let menu = NativeDialogFrame::compile(&Engine::default(), &mut atlas, view).unwrap();
        let dialog = dialog_list(&menu, PageId(17));
        assert_eq!(dialog.get_string("type"), Some("minecraft:dialog_list"));
        assert_eq!(
            dialog.get_compound("title").unwrap().get_string("font"),
            Some("forma:ui")
        );
        assert!(dialog.get_list("dialogs").unwrap().is_empty());
        assert!(dialog.get_compound("action").is_none());
        assert!(dialog.get_compound("exit_action").is_none());
        assert_eq!(dialog.get_bool("can_close_with_escape"), Some(true));
        assert_eq!(dialog.get_bool("pause"), Some(false));
        assert_eq!(dialog.get_string("after_action"), Some("none"));
        let body = dialog.get_list("body").unwrap()[0]
            .extract_compound()
            .unwrap();
        assert_eq!(body.get_string("type"), Some("minecraft:plain_message"));
        assert_eq!(body.get_int("width"), Some(menu.stream().peak + 8));
        let contents = body.get_compound("contents").unwrap();
        assert_eq!(contents.get_string("font"), Some("forma:ui"));
        assert_eq!(contents.get_int("shadow_color"), Some(0));
        let mut clicks = 0;
        let mut lines = String::new();
        for tag in contents.get_list("extra").unwrap() {
            let part = tag.extract_compound().unwrap();
            let value = part.get_string("text").unwrap();
            if let Some(event) = part.get_compound("click_event") {
                assert_eq!(event.get_string("action"), Some("custom"));
                assert_eq!(event.get_string("id"), Some("forma:menu/17/0"));
                assert_eq!(value, menu.hotspots()[clicks].glyph.to_string());
                clicks += 1;
            }
            lines.push_str(value);
        }
        assert_eq!(clicks, menu.hotspots().len());
        assert!(clicks > 1);
        assert_eq!(
            lines.lines().count(),
            1 + usize::from(menu.height().div_ceil(LINE_HEIGHT))
        );
        for (row, line) in lines
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.is_empty())
        {
            let mut pen = 0;
            for code in line.chars() {
                pen += atlas.advance(code).unwrap();
                assert!(pen <= menu.stream().peak);
            }
            assert_eq!(
                pen,
                if row < 2 {
                    menu.stream().advance
                } else {
                    menu.stream().peak
                }
            );
        }
        let packet = CPlayShowDialog::new(IdOr::Value(DialogNBT::from_nbt(&dialog)));
        let mut bytes = Vec::new();
        packet
            .write_packet_data(&mut bytes, &JavaMinecraftVersion::V_26_4)
            .unwrap();
        assert_eq!(&bytes[..2], &[0, 10]);
        let mut reader =
            pumpkin_nbt::deserializer::NbtReadHelperJava::new(std::io::Cursor::new(&bytes[1..]));
        assert_eq!(
            pumpkin_nbt::Nbt::read_unnamed(&mut reader)
                .unwrap()
                .root_tag,
            dialog
        );
    }
}
