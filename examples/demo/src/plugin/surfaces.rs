//! Per-connection mounts. Commands and menu actions update the same handles.
use super::{PlayerSlot, PlayerUi};
use crate::{
    demo::{
        Demo, DemoPage,
        displays::{Command as Display, Settings},
    },
    music,
};
use forma::model::SoundCue;
use forma_pumpkin::prelude::*;
use pumpkin::entity::player::Player;
use std::sync::Arc;

pub(super) struct Playback {
    pub handle: HudHandle,
    transport: State<(music::Player, std::time::Duration)>,
    last_beat: u64,
    start: music::Player,
    started: std::time::Instant,
}

impl PlayerUi {
    pub(super) fn refresh(&mut self, demo: &mut Demo) {
        self.board.take_if(|handle| !handle.is_open());
        self.score.take_if(|handle| !handle.is_open());
        demo.displays.board = self.board.is_some();
        demo.displays.score = self.score.is_some();
        if self.music.take_if(|p| !p.handle.is_open()).is_some() {
            demo.music.apply(music::Command::Stop);
        }
        if let Some(playback) = &self.music {
            demo.music = playback.current();
        }
    }

    pub(super) fn configure(
        &mut self,
        ui: &Forma,
        player: &Player,
        command: Display,
        previous: Settings,
        settings: Settings,
    ) -> Result<(), Error> {
        if command == Display::Score {
            if settings.score {
                self.score = Some(ui.show_hud(player, self.host.hud("score")?)?);
            } else if let Some(hud) = &self.score {
                hud.close()?;
                self.score = None;
            }
            return Ok(());
        }
        if !settings.board {
            if let Some(board) = &self.board {
                board.close()?;
                self.board = None;
            }
            return Ok(());
        }
        let access = |public| {
            if public {
                Audience::all()
            } else {
                Audience::only([player.gameprofile.id])
            }
        };
        if let Some(board) = &self.board
            && command != Display::MoveHere
        {
            match command {
                Display::Width(width) => board.set_scale(width.blocks())?,
                Display::Audience | Display::Operators => {
                    board.set_access(access(settings.public), access(settings.interactive))?
                }
                Display::Distance(distance) => {
                    let pose = board.pose()?;
                    let yaw = pose.angles()[0] as f32 - 180. - previous.angle.degrees();
                    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
                    let delta = distance.blocks() - previous.distance.blocks();
                    let [x, y, z] = pose.position();
                    board.set_position(pumpkin_util::math::vector3::Vector3::new(
                        x - sin * delta,
                        y,
                        z + cos * delta,
                    ))?;
                }
                Display::Angle(angle) => {
                    let [yaw, pitch, _] = board.pose()?.angles().map(|v| v as f32);
                    board.set_rotation(yaw - previous.angle.degrees() + angle.degrees(), pitch)?;
                }
                _ => {}
            }
            return Ok(());
        }
        // Only an active menu can reach this point. A pending download never
        // creates a panel for other players.
        if !ui.ready(player) {
            return Err(Error::Unavailable("resource pack"));
        }
        let yaw = player.rotation().0;
        let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
        let mut center = player.eye_position();
        center.x -= sin * settings.distance.blocks();
        center.z += cos * settings.distance.blocks();
        let next = ui.place_world(
            self.host
                .world("board", &player.world())?
                .position([center.x, center.y, center.z])
                .scale(settings.width.blocks())
                .audience(access(settings.public))
                .operators(access(settings.interactive))
                .rotation(yaw + 180. + settings.angle.degrees(), 0.)
                .view_distance(40.),
        )?;
        // Moving to a different dimension needs a new mount. Keep the old
        // one until its replacement is registered.
        if let Some(old) = &self.board
            && let Err(error) = old.close()
            && !error.is_obsolete()
        {
            next.close()?;
            return Err(error);
        }
        self.board = Some(next);
        Ok(())
    }

    pub(super) fn play(
        &mut self,
        ctx: &EventContext<'_>,
        slot: &PlayerSlot,
        start: music::Player,
    ) -> Result<(), Error> {
        let Some(delay) = start.next_beat() else {
            if let Some(old) = &self.music {
                old.handle.close()?;
                self.music = None;
            }
            return Ok(());
        };
        if let Some(playback) = &mut self.music {
            playback.schedule(slot, delay)?;
            playback.start = start;
            playback.started = std::time::Instant::now();
            playback.last_beat = start.beat();
            playback.transport.set((start, ctx.motion_time()));
            sound(ctx, start);
            return Ok(());
        }
        let ui = ctx.ui();
        let transport = ui.state((start, ctx.motion_time()));
        let content = transport.bind(|(player, time)| player.hud_at(Some(*time)));
        let handle = ui.show_hud(
            ctx.player,
            Hud::new(content).placement(music::LAYOUT).order(1),
        )?;
        let playback = Playback {
            handle,
            transport,
            last_beat: start.beat(),
            start,
            started: std::time::Instant::now(),
        };
        if let Err(error) = playback.schedule(slot, delay) {
            playback.handle.close()?;
            return Err(error);
        }
        sound(ctx, start);
        self.music = Some(playback);
        Ok(())
    }
}

impl Playback {
    pub(super) fn set_volume(&mut self, volume: music::Volume) {
        self.start.volume = volume;
    }

    fn current(&self) -> music::Player {
        let mut player = self.start;
        player.advance(self.started.elapsed());
        player
    }

    // The mount owns one replaceable timer. Sample the current position so
    // late ticks skip missed notes and switching tracks never stacks timers.
    fn schedule(&self, slot: &PlayerSlot, delay: std::time::Duration) -> Result<(), Error> {
        let slot = Arc::downgrade(slot);
        let handle = self.handle.clone();
        self.handle.after(delay, move |ctx| {
            let Some(slot) = slot.upgrade() else {
                return Ok(());
            };
            let mut views = slot.lock().map_err(|_| Error::Poisoned("player UI"))?;
            let Some(playback) = views.music.as_mut().filter(|_| handle.is_open()) else {
                return Ok(());
            };
            let player = playback.current();
            if let Some(delay) = player.next_beat() {
                playback.schedule(&slot, delay)?;
                if playback.last_beat == player.beat() {
                    return Ok(());
                }
                sound(ctx, player);
                playback.last_beat = player.beat();
            } else {
                handle.close()?;
                views.music = None;
            }
            // Do not rebuild other pages on each beat. The menu indicator
            // needs a single update when playback finishes.
            if views
                .session
                .read(|s| s.demo.page() == DemoPage::Music || !player.playing())
            {
                let mut next = views.session.read(Clone::clone);
                next.demo.music = player;
                views.session.replace(next);
            }
            Ok(())
        })
    }
}

fn sound(ctx: &EventContext<'_>, player: music::Player) {
    let Some((lead, bass)) = player.notes() else {
        return;
    };
    let level = f32::from(player.volume.percent()) / 100.;
    if level == 0. {
        return;
    }
    // Pitch 1.0 is F#4 on harp and F#2 on bass. Send only to this listener.
    let pitch = |note: u8, center: f32| 2_f32.powf((f32::from(note) - center) / 12.);
    ctx.play_sound(
        &SoundCue::new("minecraft:block.note_block.harp")
            .pitch(pitch(lead, 66.))
            .volume(0.55 * level),
    );
    if let Some(bass) = bass {
        ctx.play_sound(
            &SoundCue::new("minecraft:block.note_block.bass")
                .pitch(pitch(bass, 42.))
                .volume(0.4 * level),
        );
    }
}
