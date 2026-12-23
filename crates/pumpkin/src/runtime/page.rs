use super::{LiveNativeDialog, registry::SlotState};
use crate::{
    CanvasFrame, Connection, Error, FormDialog, Key, NativeDialogFrame, PageId, Runtime, dialog,
    screen::{ActiveScreen, Update},
};
use pumpkin::entity::player::Player;
use std::sync::{Arc, Weak};

pub enum Prepared<Action> {
    NativeDialog(Arc<NativeDialogFrame<Action>>),
    Screen(Arc<CanvasFrame<Action>>),
    NativeForm(FormDialog<Action>),
}

pub(crate) struct ActivePage<Action> {
    pub id: PageId,
    pub state: PageState<Action>,
}

pub(crate) enum PageState<Action> {
    NativeDialog(std::collections::HashMap<forma::projection::TargetId, Action>),
    LiveNativeDialog(Box<LiveNativeDialog<Action>>),
    NativeForm(FormDialog<Action>),
    Screen(Box<ActiveScreen<Action>>),
}

impl Runtime {
    pub(crate) fn show(
        &self,
        player: &Player,
        id: PageId,
        expected: Option<PageId>,
        screen: Prepared<usize>,
    ) -> Result<PageId, Error> {
        let user = Connection::of(player)?;
        self.pages.present(user, expected, |active, previous| {
            if player.client.closed() {
                return Err(Error::Disconnected);
            }
            match screen {
                Prepared::Screen(frame) => {
                    if let SlotState::Active(ActivePage {
                        id: handle,
                        state: PageState::Screen(screen),
                    }) = active
                    {
                        screen.commit(frame, Update::Replace)?;
                        *handle = id;
                    } else {
                        let screen = ActiveScreen::open(
                            player,
                            frame,
                            Weak::clone(&self.context),
                            Arc::clone(&self.compositor),
                        )?;
                        if previous.is_some() {
                            dialog::clear(player)?;
                        }
                        *active = SlotState::Active(ActivePage {
                            id,
                            state: PageState::Screen(Box::new(screen)),
                        });
                    }
                }
                Prepared::NativeDialog(menu) => {
                    let owner = if menu.exit().is_some() {
                        let owner = player
                            .world()
                            .get_player_by_uuid(player.gameprofile.id)
                            .filter(|owner| std::ptr::eq(owner.as_ref(), player))
                            .ok_or(Error::Expired)?;
                        Arc::downgrade(&owner)
                    } else {
                        Weak::new()
                    };
                    dialog::send(player, &dialog::dialog_list(&menu, id))?;
                    *active = SlotState::Active(ActivePage {
                        id,
                        state: if menu.exit().is_some() {
                            PageState::LiveNativeDialog(Box::new(LiveNativeDialog::new(
                                menu, owner,
                            )))
                        } else {
                            PageState::NativeDialog(Arc::unwrap_or_clone(menu).into_actions())
                        },
                    });
                }
                Prepared::NativeForm(input) => {
                    dialog::send(player, &input.dialog(id))?;
                    *active = SlotState::Active(ActivePage {
                        id,
                        state: PageState::NativeForm(input),
                    });
                }
            }
            if let Some(previous) = previous {
                self.retire_route(Key::Page(previous));
            }
            Ok(id)
        })
    }
    pub fn close(&self, player: &Player, id: PageId) -> Result<(), Error> {
        self.retire(player, Close::Explicit(id))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Close {
    Explicit(PageId),
    Exit(PageId),
    Interrupt,
}
impl Runtime {
    pub(crate) fn retire(&self, player: &Player, reason: Close) -> Result<(), Error> {
        let user = Connection::of(player)?;
        self.pages.retire(
            user,
            |frame| match reason {
                Close::Explicit(id) => frame.id == id,
                Close::Exit(id) => {
                    frame.id == id && matches!(frame.state, PageState::LiveNativeDialog(_))
                }
                Close::Interrupt => {
                    matches!(
                        frame.state,
                        PageState::Screen(_) | PageState::LiveNativeDialog(_)
                    )
                }
            },
            |frame| {
                if player.client.closed() {
                    return Err(Error::Disconnected);
                }
                match &mut frame.state {
                    PageState::Screen(screen) if matches!(reason, Close::Interrupt) => {
                        screen.interrupt()?
                    }
                    PageState::Screen(screen) => screen.close()?,
                    PageState::LiveNativeDialog(_) => dialog::clear(player)?,
                    _ if matches!(reason, Close::Explicit(_)) => dialog::clear(player)?,
                    _ => {}
                }
                self.retire_route(Key::Page(frame.id));
                Ok(())
            },
        )
    }
}

impl<A> ActivePage<A> {
    pub(crate) fn shutdown(&mut self) -> Result<(), Error> {
        match &mut self.state {
            PageState::Screen(screen) => screen.close(),
            PageState::LiveNativeDialog(dialog) => match dialog.player.upgrade() {
                Some(player) if !player.client.closed() => dialog::clear(&player),
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }
}
