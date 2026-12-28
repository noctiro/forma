use super::{Client, Forma, driver};
use crate::package::IndexSource;
use crate::{Error, Package, Runtime, resources::Packs};
use pumpkin::plugin::{Context, Payload};
use std::{
    any::Any,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

const SERVICE: &str = "forma:runtime/v1";
impl Payload for Runtime {
    fn get_name_static() -> &'static str {
        // Pumpkin compares the payload name before interpreting the shared Rust type.
        static NAME: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
                "{SERVICE}/{}/motion-channel-clock/cursor/native-26.4/index-{}",
                env!("CARGO_PKG_VERSION"),
                forma::assets::INDEX_VERSION
            )
        });
        &NAME
    }
    fn get_name(&self) -> &'static str {
        Self::get_name_static()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

async fn lookup(context: &Context) -> Result<Option<Arc<Runtime>>, Error> {
    let runtime = context.get_service::<Runtime>(SERVICE).await;
    // A retained Context can outlive its plugin, including across the lookup.
    if context.is_sealed() {
        return Err(Error::Expired);
    }
    Ok(runtime)
}

impl Client {
    pub(super) async fn connect(&self) -> Result<(), Error> {
        let context = self.context.upgrade().ok_or(Error::Expired)?;
        // Pumpkin loads native plugins in no guaranteed order. A dependent plugin
        // may register its driver before the host has published the service.
        let runtime = lookup(&context).await?;
        if self.stopped.load(Ordering::Acquire) {
            return Err(Error::Expired);
        }
        if let Some(rt) = runtime {
            if !rt.host || !rt.packs.matches(&self.package) {
                return Err(Error::Unavailable(
                    "Forma host, resource pack or delivery mode does not match this bundle",
                ));
            }
            if self.runtime.set(Arc::clone(&rt)).is_ok() {
                rt.connect(&self.inbox);
            }
        }
        Ok(())
    }
}
impl Forma {
    /// Install the plugin client during load or attach it to the shared host.
    ///
    /// # Errors
    ///
    /// Rejects a conflicting runtime, mismatched pack configuration or expired context.
    pub async fn install(context: &Arc<Context>, package: Package) -> Result<Self, Error> {
        Self::attach(context, package, false).await
    }
    /// Entry point for the bundle's host only.
    ///
    /// # Errors
    ///
    /// Requires a package with an index and rejects an expired context or an existing runtime.
    pub async fn host(context: &Arc<Context>, package: Package) -> Result<Self, Error> {
        if !package.owns_runtime() {
            return Err(Error::InvalidInput("the host requires a packaged index"));
        }
        Self::attach(context, package, true).await
    }
    async fn attach(context: &Arc<Context>, package: Package, host: bool) -> Result<Self, Error> {
        let app = Arc::new(Client {
            context: Arc::downgrade(context),
            runtime: OnceLock::new(),
            package,
            inbox: Arc::default(),
            mounts: Default::default(),
            scenes: Default::default(),
            frames: Default::default(),
            start: Instant::now(),
            stopped: AtomicBool::new(false),
            locales: Arc::default(),
            leave: OnceLock::new(),
        });
        if let IndexSource::Provided(index) = &app.package.index {
            if lookup(context).await?.is_some() {
                return Err(Error::Unavailable(
                    "a Forma runtime is already installed, use a shared bundle",
                ));
            }
            let rt = Runtime::install(context, Packs::new(&app.package), Arc::clone(index), host);
            if !host {
                rt.connect(&app.inbox);
            }
            context.register_service(SERVICE, Arc::clone(&rt)).await;
            // Pumpkin silently refuses new services once unload starts.
            if !lookup(context)
                .await?
                .is_some_and(|service| Arc::ptr_eq(&service, &rt))
            {
                return Err(Error::Expired);
            }
            app.runtime.set(rt).map_err(|_| Error::Expired)?;
        } else {
            app.connect().await?;
        }
        if !host {
            driver::register(context, &app);
        }
        Ok(Self(app))
    }
}
