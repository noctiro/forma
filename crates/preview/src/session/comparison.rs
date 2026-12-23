//! A second visible login. Only local publication state moves on a focus change.
//! The store, clock, background queue and resources stay in PreviewSession.
use super::*;

pub(super) struct Companion<A: PreviewApp> {
    pub(super) active: Connection<A>,
    slot: usize,
    pub(super) publication: Publication,
    focus: Option<usize>,
    memory: forma_runtime::FocusMemory,
    hover: Option<crate::WorldHover>,
    environment: crate::PreviewEnvironment,
    encoder: crate::snapshot::Encoder,
    interaction: u64,
    next_delay: Option<Duration>,
    pending: Option<Change>,
    retry_scroll: Option<Box<PreviewSurface<A::Action>>>,
}
impl<A: PreviewApp> Companion<A> {
    fn exchange(&mut self, session: &mut PreviewSession<A>) {
        use std::mem::swap;
        swap(&mut self.active, &mut session.active);
        swap(&mut self.slot, &mut session.player);
        swap(&mut self.publication, &mut session.publication);
        swap(&mut self.focus, &mut session.focus);
        swap(&mut self.memory, &mut session.memory);
        swap(&mut self.hover, &mut session.world_hover);
        swap(&mut self.environment, &mut session.environment);
        swap(&mut self.encoder, &mut session.encoder);
        swap(&mut self.interaction, &mut session.revision.interaction);
        swap(&mut self.next_delay, &mut session.next_delay);
        swap(&mut self.pending, &mut session.pending);
        swap(&mut self.retry_scroll, &mut session.retry_scroll);
    }
}
impl<A: PreviewApp> PreviewSession<A> {
    /// The other visible login, if comparison is enabled.
    pub fn compared_player(&self) -> Option<usize> {
        self.companion.as_ref().map(|peer| peer.slot)
    }

    /// Show a second player, or return that player to the background.
    /// New players open the current entry. Existing logins retain their pages.
    /// # Errors
    /// Rejects duplicate or invalid logins and a pending action.
    pub fn compare(&mut self, slot: Option<usize>) -> Result<(), String> {
        if self.has_pending_action()
            || slot.is_some_and(|i| i == self.player || i >= self.app.player_count())
        {
            return Err("invalid comparison player".into());
        }
        if slot == self.compared_player() {
            return Ok(());
        }
        let next = if let Some(slot) = slot {
            let saved = self.background.remove(slot);
            let fresh = saved.is_none();
            let mut active = saved.unwrap_or_else(|| self.connect(slot));
            active.resume(&self.shared, self.visual_time);
            if fresh && active.local.active_entry() != self.active.local.active_entry() {
                let mut change = PreviewUpdate {
                    window: active.window(),
                    now: self.visual_time,
                    shared: Cow::Borrowed(&self.shared),
                    remount: false,
                };
                active
                    .local
                    .open(&mut change, self.active.local.active_entry())?;
                if let Cow::Owned(shared) = change.shared {
                    self.shared = shared;
                    self.background
                        .shared_changed(&self.shared, self.visual_time);
                    self.active.resume(&self.shared, self.visual_time);
                }
                active.remount(&self.shared);
            }
            if active.advanced < self.visual_time
                && active.advance(self.visual_time, &mut self.shared)
            {
                self.active.resume(&self.shared, self.visual_time);
                self.background
                    .shared_changed(&self.shared, self.visual_time);
            }
            Some(Box::new(Companion {
                active,
                slot,
                publication: Publication::Restoring,
                focus: None,
                memory: Default::default(),
                hover: None,
                environment: self.environment,
                encoder: Default::default(),
                interaction: 0,
                next_delay: None,
                pending: None,
                retry_scroll: None,
            }))
        } else {
            None
        };
        if let Some(mut old) = std::mem::replace(&mut self.companion, next) {
            if old.active.suspend(&mut self.shared) {
                self.active.resume(&self.shared, self.visual_time);
                self.background
                    .shared_changed(&self.shared, self.visual_time);
            }
            old.active.park(old.hover);
            self.background
                .insert(old.slot, old.active, &self.shared, self.visual_time);
        }
        Ok(())
    }

    pub(super) fn focus_companion(&mut self) -> Result<(), String> {
        if self.has_pending_action() {
            return Err("pending frame".into());
        }
        self.cancel_drag()?;
        self.pressed = None;
        self.gesture_owner = None;
        self.wheel_chain = None;
        let mut peer = self.companion.take().ok_or("no comparison player")?;
        peer.exchange(self);
        self.companion = Some(peer);
        self.active.resume(&self.shared, self.visual_time);
        Ok(())
    }

    // Capture and gesture state belong exclusively to the interactive side.
    // A failed companion publication never changes the active frame.
    pub(super) fn pair_snapshot(&mut self, mut json: String) -> Result<String, String> {
        let Some(mut peer) = self.companion.take() else {
            return Ok(json);
        };
        let capture = self.capture.take();
        let pressed = self.pressed.take();
        let gesture = self.gesture_owner.take();
        let revision = self.revision.visual;
        peer.exchange(self);
        self.revision.visual = revision.saturating_sub(1);
        self.active.resume(&self.shared, self.visual_time);
        self.rendering_peer = true;
        let result = self.render();
        self.rendering_peer = false;
        peer.exchange(self);
        self.capture = capture;
        self.pressed = pressed;
        self.gesture_owner = gesture;
        self.revision.visual = revision;
        if result.is_ok() {
            self.next_delay = self.next_delay.into_iter().chain(peer.next_delay).min();
        }
        let slot = peer.slot;
        self.companion = Some(peer);
        if json.pop() != Some('}') {
            return Err("invalid snapshot encoding".into());
        }
        json.push_str(r#","comparison":"#);
        json.push_str(&slot.to_string());
        match result {
            Ok(other) => {
                json.push_str(r#","peer":"#);
                json.push_str(&other);
            }
            Err(error) => {
                json.push_str(r#","peerError":"#);
                json.push_str(&serde_json::to_string(&error).map_err(|e| e.to_string())?);
            }
        }
        json.push('}');
        Ok(json)
    }
}
