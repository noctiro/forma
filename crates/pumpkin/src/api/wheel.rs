//! One wheel gesture can cross retained, lazy and controlled viewports.
//! Compute the proposal against one frame and keep all motion private until
//! the owning program has validated the complete action chain.
use super::EventContext;
use crate::{Connection, Error, Interaction, Key, Runtime, runtime::PageState};
use forma_model::{Input, ScrollInput};
use forma_render::{CanvasFrame, WorldPanelFrame};
use forma_runtime::Session;
use pumpkin::entity::player::Player;
use std::sync::Arc;

pub(crate) enum Dispatch<'a, A> {
    Action(&'a A),
    Wheel(&'a [A], &'a WheelUpdate),
}

enum RetainedFrame {
    Screen(Arc<CanvasFrame<usize>>, Arc<CanvasFrame<usize>>),
    Panel(Arc<WorldPanelFrame<usize>>, Arc<WorldPanelFrame<usize>>),
}

pub(crate) struct WheelUpdate {
    pub actions: Vec<(usize, ScrollInput)>,
    generation: u64,
    retained: Option<RetainedFrame>,
}

impl WheelUpdate {
    pub(super) fn prepare(
        rt: &Runtime,
        player: &Player,
        event: &Interaction,
        point: [i32; 2],
        deltas: &[[i32; 2]],
    ) -> Result<Self, Error> {
        let user = Connection::of(player)?;
        match event.key {
            Key::Page(id) => {
                let frame = rt.pages.with_frame(user, |page| {
                    let PageState::Screen(screen) = &page.state else {
                        return Err(Error::Expired);
                    };
                    if page.id != id || screen.revision.interaction != event.generation {
                        return Err(Error::Expired);
                    }
                    Ok(Arc::clone(&screen.frame))
                })?;
                let update = frame.scrolled_batch_at(
                    &rt.index,
                    point,
                    deltas,
                    (!frame.motion.reduced).then(crate::visual_time),
                )?;
                Ok(Self {
                    actions: update.actions,
                    generation: event.generation,
                    retained: update
                        .frame
                        .map(|next| RetainedFrame::Screen(frame, Arc::new(next))),
                })
            }
            Key::World(id) => {
                let (frame, motion) = rt.panels.wheel_frame(id, user, event.generation)?;
                let update = frame.scrolled_batch_at(
                    &rt.index,
                    point,
                    deltas,
                    motion.then(crate::visual_time),
                )?;
                Ok(Self {
                    actions: update.actions,
                    generation: event.generation,
                    retained: update
                        .frame
                        .map(|next| RetainedFrame::Panel(frame, Arc::new(next))),
                })
            }
            Key::Hud(_) => Err(Error::Expired),
        }
    }

    pub fn remember(&self, session: &mut Arc<Session>) {
        let regions = match &self.retained {
            Some(RetainedFrame::Screen(_, next)) => next.declared_scroll_regions(),
            Some(RetainedFrame::Panel(_, next)) => next.declared_scroll_regions(),
            None => return,
        };
        let session = Arc::make_mut(session);
        for region in regions {
            session.remember_retained(region);
        }
    }

    pub fn commit(&self, ctx: &EventContext<'_>, managed: bool) -> Result<(), Error> {
        self.publish(ctx.client.runtime()?, ctx.player, ctx.key, managed)
    }

    pub(super) fn publish(
        &self,
        rt: &Runtime,
        player: &Player,
        key: Key,
        managed: bool,
    ) -> Result<(), Error> {
        rt.route(key)?;
        let user = Connection::of(player)?;
        match (&self.retained, key) {
            (None, Key::Page(id)) if rt.revision(player, id)?.interaction == self.generation => {
                Ok(())
            }
            (None, Key::World(id))
                if rt
                    .panels
                    .generation(id, player)
                    .is_some_and(|current| current == self.generation) =>
            {
                Ok(())
            }
            (Some(RetainedFrame::Screen(previous, next)), Key::Page(id)) => {
                rt.pages.with_frame(user, |page| {
                    let PageState::Screen(screen) = &mut page.state else {
                        return Err(Error::Expired);
                    };
                    if page.id != id || !Arc::ptr_eq(&screen.frame, previous) {
                        return Err(Error::Expired);
                    }
                    screen.commit(Arc::clone(next), crate::screen::Update::Patch)
                })
            }
            (Some(RetainedFrame::Panel(previous, next)), Key::World(id)) => {
                rt.panels.commit_wheel(id, user, previous, next, managed)
            }
            _ => Err(Error::Expired),
        }
    }
}

pub(super) fn direct<A>(
    handler: impl Fn(&EventContext<'_>, &A) -> Result<(), Error> + Send + Sync + 'static,
) -> super::spec::Handler<A> {
    Arc::new(move |ctx, dispatch| match dispatch {
        Dispatch::Action(action) => handler(ctx, action),
        Dispatch::Wheel(values, wheel) => {
            // Direct callbacks own any external changes they make. They can
            // replace or close their mount, so check the route between actions.
            wheel.commit(ctx, false)?;
            for &(index, movement) in &wheel.actions {
                if !ctx.is_open() {
                    break;
                }
                handler(
                    &ctx.with_input(&Input::Scroll(movement)),
                    values.get(index).ok_or(Error::Expired)?,
                )?;
            }
            Ok(())
        }
    })
}
