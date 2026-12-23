//! Locale preferences live with the application client, never the shared server runtime.
use super::{Client, Forma};
use crate::{Connection, Error, lock, schedule::Task};
use forma_i18n::{Catalog, LocalePreference, Localizer};
use forma_runtime::Viewer;
use pumpkin::entity::player::Player;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

#[derive(Default)]
struct Settings {
    client: String,
    preference: LocalePreference,
    programs: HashMap<u64, LocalePreference>,
}
impl Settings {
    fn preference_for(&self, program: Option<u64>) -> &LocalePreference {
        program
            .and_then(|id| self.programs.get(&id))
            .unwrap_or(&self.preference)
    }
}
type Changed = dyn Fn(Connection, &str) + Send + Sync;
#[derive(Default)]
pub(crate) struct Locales {
    next_program: AtomicU64,
    sessions: Mutex<HashMap<Viewer, Settings>>,
    changed: OnceLock<Box<Changed>>,
}
/// A host and all of its mounts share one override per login.
#[derive(Default)]
pub(crate) struct ProgramLocales {
    owner: Arc<Locales>,
    id: u64,
}
impl ProgramLocales {
    pub(crate) fn resolve(
        &self,
        catalog: Option<&'static Catalog>,
        viewer: Option<Viewer>,
    ) -> Option<Localizer> {
        self.owner.resolve(catalog, viewer, Some(self.id))
    }
    pub(crate) fn set(
        &self,
        ui: &Forma,
        player: &Player,
        preference: LocalePreference,
    ) -> Result<(), Error> {
        let user = Connection::of(player)?;
        let viewer = self.owner.remember(player)?;
        {
            let mut sessions = lock(&self.owner.sessions);
            let settings = sessions.entry(viewer).or_default();
            if settings.programs.get(&self.id) == Some(&preference) {
                return Ok(());
            }
            settings.programs.insert(self.id, preference);
        }
        ui.0.invalidate_locale(user);
        Ok(())
    }
}
impl Drop for ProgramLocales {
    fn drop(&mut self) {
        for settings in lock(&self.owner.sessions).values_mut() {
            settings.programs.remove(&self.id);
        }
    }
}
impl Locales {
    fn resolve(
        &self,
        catalog: Option<&'static Catalog>,
        viewer: Option<Viewer>,
        program: Option<u64>,
    ) -> Option<Localizer> {
        let catalog = catalog?;
        let sessions = lock(&self.sessions);
        Some(viewer.and_then(|v| sessions.get(&v)).map_or_else(
            || catalog.default_locale(),
            |s| catalog.select(s.preference_for(program), &s.client),
        ))
    }
    pub(super) fn forget(&self, user: Connection) {
        lock(&self.sessions).remove(&user.viewer());
    }
    pub(super) fn remember(&self, player: &Player) -> Result<Viewer, Error> {
        let viewer = Connection::of(player)?.viewer();
        let mut sessions = lock(&self.sessions);
        let settings = sessions.entry(viewer).or_default();
        settings.client.clone_from(&player.config.load().locale);
        Ok(viewer)
    }
    pub(super) fn ensure(&self, user: Connection, get: impl FnOnce() -> Option<String>) {
        if lock(&self.sessions).contains_key(&user.viewer()) {
            return;
        }
        if let Some(client) = get() {
            lock(&self.sessions)
                .entry(user.viewer())
                .or_insert_with(|| Settings {
                    client,
                    ..Default::default()
                });
        }
    }
}
impl Client {
    pub(super) fn language_changed(&self, player: &Player) {
        let Ok(user) = Connection::of(player) else {
            return;
        };
        if player.client.closed() {
            return;
        }
        let current = player.config.load();
        {
            let mut sessions = lock(&self.locales.sessions);
            let settings = sessions.entry(user.viewer()).or_default();
            settings.client.clone_from(&current.locale);
            if settings.preference != LocalePreference::Auto
                && !settings
                    .programs
                    .values()
                    .any(|p| *p == LocalePreference::Auto)
            {
                return;
            }
        }
        if let Some(callback) = self.locales.changed.get() {
            callback(user, &current.locale)
        }
        self.invalidate_locale(user);
    }
    fn invalidate_locale(&self, user: Connection) {
        let now = Instant::now();
        for (key, slot) in self.for_player(user) {
            if !matches!(lock(&slot).surface, super::spec::Surface::NativeForm(_)) {
                self.inbox.schedule(key, Task::Render, now);
            }
        }
    }
}
impl Forma {
    pub(crate) fn program_locales(&self) -> Arc<ProgramLocales> {
        Arc::new(ProgramLocales {
            owner: Arc::clone(&self.0.locales),
            id: self.0.locales.next_program.fetch_add(1, Ordering::Relaxed),
        })
    }
    /// Resolve the active language for a low-level mount.
    ///
    /// # Errors
    /// Returns an error for non-Java players.
    pub fn localizer(
        &self,
        player: &Player,
        catalog: &'static Catalog,
    ) -> Result<Localizer, Error> {
        let viewer = self.0.locales.remember(player)?;
        Ok(self
            .0
            .locales
            .resolve(Some(catalog), Some(viewer), None)
            .unwrap_or_default())
    }
    /// Set this plugin's preference for the current login. Auto reads the latest client setting.
    ///
    /// # Errors
    /// Returns an error for non-Java players.
    pub fn set_locale(&self, player: &Player, preference: LocalePreference) -> Result<(), Error> {
        let user = Connection::of(player)?;
        let viewer = self.0.locales.remember(player)?;
        {
            let mut sessions = lock(&self.0.locales.sessions);
            let settings = sessions.entry(viewer).or_default();
            if settings.preference == preference {
                return Ok(());
            }
            settings.preference = preference;
        }
        self.0.invalidate_locale(user);
        Ok(())
    }
    /// Observe automatic client language changes for custom low-level views.
    ///
    /// # Errors
    /// Rejects installation of a second handler on the same plugin.
    pub fn on_locale_change(
        &self,
        handler: impl Fn(Connection, &str) + Send + Sync + 'static,
    ) -> Result<(), Error> {
        self.0
            .locales
            .changed
            .set(Box::new(handler))
            .map_err(|_| Error::InvalidInput("locale handler already installed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_runtime::{ConnectionId, PlayerId};

    #[test]
    fn program_preferences_are_scoped_and_released() {
        let viewer = Viewer {
            player: PlayerId(2),
            connection: ConnectionId(4),
        };
        let scope = ProgramLocales::default();
        let owner = Arc::clone(&scope.owner);
        let fixed = LocalePreference::Fixed("ar-EG".into());
        let mut settings = Settings {
            preference: fixed.clone(),
            ..Default::default()
        };
        settings.programs.insert(scope.id, LocalePreference::Auto);
        assert_eq!(
            settings.preference_for(Some(scope.id)),
            &LocalePreference::Auto
        );
        assert_eq!(settings.preference_for(Some(scope.id + 1)), &fixed);
        assert_eq!(settings.preference_for(None), &fixed);
        lock(&owner.sessions).insert(viewer, settings);
        drop(scope);
        assert!(lock(&owner.sessions)[&viewer].programs.is_empty());
    }
}
