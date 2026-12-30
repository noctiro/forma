use super::{PlayerSlot, PlayerUi};
use crate::demo::{Action, Demo, DemoPage, GuildProfile, HEIGHT, Presentation, WIDTH};
use forma_pumpkin::prelude::*;
use pumpkin::entity::player::Player;
use pumpkin_util::text::TextComponent;
use std::{sync::Arc, time::Instant};

#[derive(Clone)]
pub(super) struct Session {
    pub(super) demo: Demo,
    guild: GuildProfile,
    sampled: Instant,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            demo: Demo::default(),
            guild: GuildProfile::default(),
            sampled: Instant::now(),
        }
    }
}

impl Session {
    fn profile(&mut self, player: &Player) -> Result<(), Error> {
        if self.demo.page().profile_interval().is_some() {
            let server = player
                .world()
                .server
                .upgrade()
                .ok_or(Error::Unavailable("server"))?;
            self.demo
                .profile(&player.gameprofile.name, server.get_player_count());
        }
        Ok(())
    }
    fn build_page(&self, state: &State<Self>, slot: &PlayerSlot) -> Result<Page<Action>, Error> {
        let screen: Page<Action> = match self.demo.page().presentation() {
            Presentation::Screen => {
                let theme = self.demo.theme();
                Page::screen(state.try_bind(|s| s.demo.screen_view().map(|(view, _)| view)))
                    .motion(theme.motion)
                    .cursor_style(theme.cursor)
                    .into()
            }
            Presentation::NativeDialog => Page::native_dialog(
                forma::model::NativeDialogMode::Snapshot,
                self.demo.dialog_view()?,
            )
            .size(WIDTH, HEIGHT)
            .into(),
            Presentation::LiveNativeDialog { exit } => Page::native_dialog(
                forma::model::NativeDialogMode::Live {
                    exit: forma::model::NodeId::from_path(exit),
                },
                state.try_bind(|s| s.demo.dialog_view()),
            )
            .size(WIDTH, HEIGHT)
            .into(),
            Presentation::NativeForm => Page::native_form_actions(
                self.guild.form(self.demo.locale),
                Action::Back,
                Action::Back,
            )?,
        };
        let slot = Arc::clone(slot);
        Ok(screen.on_action(move |ctx, action| step(ctx, &slot, Some(*action))))
    }
}

pub(super) fn open(
    ui: &Forma,
    player: &Player,
    slot: &PlayerSlot,
    views: &mut PlayerUi,
    page: DemoPage,
) -> Result<(), Error> {
    let mut next = views.session.read(Clone::clone);
    views.refresh(&mut next.demo);
    next.demo.set_client_locale(&player.config.load().locale);
    next.demo.open(page);
    next.profile(player)?;
    next.sampled = Instant::now();
    let state = ui.state(next);
    let screen = state.read(|s| s.build_page(&state, slot))?;
    let handle = ui.open_page(player, screen)?;
    views.session = state;
    schedule(&handle, &views.session, slot)
}

fn step(ctx: &EventContext<'_>, slot: &PlayerSlot, action: Option<Action>) -> Result<(), Error> {
    let mut views = slot.lock().map_err(|_| Error::Poisoned("player UI"))?;
    let state = views.session.clone();
    let page = state.read(|s| s.demo.page());
    // Most dashboard polls observe no change. Avoid copying the session,
    // invalidating the canvas or restarting animation tracks in that case.
    if action.is_none() && page == DemoPage::Home && state.read(|s| s.demo.next_update().is_none())
    {
        let server = ctx
            .player
            .world()
            .server
            .upgrade()
            .ok_or(Error::Unavailable("server"))?;
        if state.read(|s| s.demo.online == server.get_player_count()) {
            return schedule(&ctx.page().ok_or(Error::Expired)?, &state, slot);
        }
    }
    let mut next = state.read(Clone::clone);
    if action.is_some() {
        views.refresh(&mut next.demo);
    }
    if page == DemoPage::PanelSettings && action == Some(Action::SharedMatch) {
        return ctx.open_page(views.host.page("match")?);
    }
    let now = Instant::now();
    next.demo.advance_server(
        now.saturating_duration_since(next.sampled).min(ctx.elapsed),
        action.is_none(),
    );
    next.sampled = now;
    if let Some(action) = action {
        if matches!(action, Action::ChooseLanguage(_)) {
            next.demo
                .set_client_locale(&ctx.player.config.load().locale);
        }
        let previous = next.demo.displays;
        next.demo.handle_input(action, ctx.input())?;
        match action {
            Action::ChooseLanguage(_) => ctx
                .ui()
                .set_locale(ctx.player, next.demo.preference.clone())?,
            Action::Display(command) => {
                if let Err(error) =
                    views.configure(&ctx.ui(), ctx.player, command, previous, next.demo.displays)
                {
                    ctx.player.send_system_message(&TextComponent::text(
                        next.demo.locale.text(crate::msg::surface_failed()),
                    ));
                    return Err(error);
                }
            }
            Action::Music(crate::music::Command::Volume(level)) => {
                if let Some(playback) = &mut views.music {
                    playback.set_volume(level);
                }
            }
            command if command.changes_transport() => views.play(ctx, slot, next.demo.music)?,
            _ => {}
        }
    }
    if let Some(form) = ctx.input().values() {
        next.guild = GuildProfile::from_values(form)?;
        let locale = next.demo.locale;
        let visibility = if next.guild.public {
            crate::msg::guild_public()
        } else {
            crate::msg::guild_private()
        };
        let saved = crate::msg::guild_saved(
            next.guild.level,
            &next.guild.name,
            next.guild.region_name(locale),
            locale.text(visibility),
        );
        ctx.player
            .send_system_message(&TextComponent::text(locale.plain(saved)));
    }
    next.profile(ctx.player)?;
    let replace = next.demo.page() != page
        || !page.presentation().can_update()
        || matches!(action, Some(Action::Motion | Action::Contrast));
    let mut handle = ctx.page().ok_or(Error::Expired)?;
    if replace {
        let candidate = ctx.ui().state(next);
        handle = handle.replace(candidate.read(|s| s.build_page(&candidate, slot))?)?;
        views.session = candidate;
    } else {
        state.replace(next);
    }
    schedule(&handle, &views.session, slot)
}

fn schedule(handle: &PageHandle, state: &State<Session>, slot: &PlayerSlot) -> Result<(), Error> {
    let delay = state.read(|s| {
        s.demo
            .next_update()
            .or_else(|| s.demo.page().profile_interval())
    });
    if let Some(delay) = delay {
        let slot = Arc::clone(slot);
        handle.after(delay, move |ctx| step(ctx, &slot, None))?;
    } else if state.read(|s| s.demo.page().presentation().can_update()) {
        handle.cancel_after()?;
    }
    Ok(())
}
