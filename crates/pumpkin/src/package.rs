//! Plugin resource configuration. Only a runtime owner supplies an index.
use crate::{Error, GlyphIndex};
use forma::assets::PackHash;
use std::sync::Arc;
use url::Url;

pub(crate) enum IndexSource {
    Provided(Arc<GlyphIndex>),
    FromHost,
}

/// How to handle a local ZIP when no download URL is configured.
/// The server cannot inspect the packs enabled on a Minecraft client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LocalPack {
    /// Wait for the plugin to call [`crate::Forma::confirm_local`].
    #[default]
    Explicit,
    /// Wait for confirmation and suggest a clickable plugin command.
    Command(String),
    /// Assume the ZIP is enabled when a player requests a screen or overlay.
    /// Merely approaching a world panel never opts a player in.
    OnRequest,
}

/// Resource index, matching archive hash and delivery options for one plugin.
pub struct Package {
    pub(crate) index: IndexSource,
    pub(crate) hash: PackHash,
    pub(crate) url: Option<Arc<str>>,
    pub(crate) local: LocalPack,
    pub(crate) layouts: Vec<(
        &'static str,
        &'static (dyn forma_render::CustomLayout + Sync),
    )>,
}
impl Package {
    pub(crate) fn owns_runtime(&self) -> bool {
        matches!(self.index, IndexSource::Provided(_))
    }

    /// Supply the runtime index and the SHA-1 of the matching client archive.
    ///
    /// # Errors
    ///
    /// Rejects an invalid glyph index or a malformed SHA-1 hash.
    pub fn new(index: &[u8], hash: &str) -> Result<Self, Error> {
        let hash = Self::parse_hash(hash)?;
        Ok(Self::from_source(
            hash,
            IndexSource::Provided(Arc::new(GlyphIndex::decode(index)?)),
        ))
    }
    /// Verify `forma.zip`, `asset-lock.json` and `forma.zip.sha1` exported with `pack --with-index`.
    ///
    /// # Errors
    ///
    /// Reports unreadable package files, an invalid index or a malformed pack hash.
    pub fn from_dir(dir: impl AsRef<std::path::Path>) -> Result<Self, Error> {
        let (index, hash) = forma_assets::verify::directory(dir.as_ref())
            .map_err(|_| Error::Unavailable("missing or inconsistent ZIP, index or checksum"))?;
        Ok(Self::from_source(
            hash,
            IndexSource::Provided(Arc::new(GlyphIndex::decode(&index)?)),
        ))
    }
    /// A client of the host built with this resource pack.
    ///
    /// # Errors
    ///
    /// Rejects a hash that is not exactly 40 hexadecimal digits.
    pub fn shared(hash: &str) -> Result<Self, Error> {
        Ok(Self::from_source(
            Self::parse_hash(hash)?,
            IndexSource::FromHost,
        ))
    }

    fn parse_hash(hash: &str) -> Result<PackHash, Error> {
        hash.parse()
            .map_err(|_| Error::InvalidInput("invalid resource pack SHA-1"))
    }

    fn from_source(hash: PackHash, index: IndexSource) -> Self {
        Self {
            index,
            hash,
            url: None,
            local: LocalPack::default(),
            layouts: Vec::new(),
        }
    }
    /// Register a custom layout using the same name as the pack builder.
    #[must_use]
    pub fn layout(
        mut self,
        name: &'static str,
        layout: &'static (dyn forma_render::CustomLayout + Sync),
    ) -> Self {
        self.layouts.push((name, layout));
        self
    }
    /// Choose the local policy. Remote delivery always waits for a client acknowledgement.
    #[must_use]
    pub fn local_pack(mut self, policy: LocalPack) -> Self {
        self.local = policy;
        self
    }
    /// Use the optional public URL configured for the entire deployment.
    ///
    /// # Errors
    ///
    /// Rejects a non-Unicode environment value or an invalid HTTP or HTTPS URL.
    pub fn with_env_url(self) -> Result<Self, Error> {
        match std::env::var("FORMA_PACK_URL") {
            Ok(value) if !value.trim().is_empty() => self.remote(value.trim()),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(Error::InvalidInput("FORMA_PACK_URL must be UTF-8"))
            }
            _ => Ok(self),
        }
    }
    /// Configure automatic downloads from a direct HTTP or HTTPS URL.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if the URL lacks a host or uses another scheme.
    pub fn remote(mut self, url: &str) -> Result<Self, Error> {
        if !Url::parse(url)
            .is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.has_host())
        {
            return Err(Error::InvalidInput(
                "expected a direct HTTP or HTTPS resource pack URL",
            ));
        }
        self.url = Some(Arc::from(url));
        Ok(self)
    }
}

/// Load the resources assigned to this plugin by the bundle builder.
/// Invoke this in the final plugin or host library.
#[cfg(forma_bundled)]
#[macro_export]
macro_rules! packaged {
    (@marker $role:literal) => {{
        #[used]
        static BUNDLE_ID: &str = $crate::__bundle_concat!(
            "forma:bundle/", ::core::env!("FORMA_PACK_SHA1"), "/", $role,
            "/index-", $crate::forma::assets::INDEX_VERSION, "/",
            $crate::forma::assets::verify::PLUGIN_RUNTIME, "/",
        );
        ::core::hint::black_box(BUNDLE_ID);
    }};
    () => {{
        ::core::cfg_select! {
            forma_package = "indexed" => {
                $crate::packaged!(@marker "indexed");
                $crate::Package::new(::core::include_bytes!(::core::env!("FORMA_INDEX")), ::core::env!("FORMA_PACK_SHA1"))
            }
            forma_package = "shared" => {
                $crate::packaged!(@marker "shared");
                $crate::Package::shared(::core::env!("FORMA_PACK_SHA1"))
            }
            _ => { ::core::compile_error!("missing Forma package role on the final plugin library") }
        }
    }};
}

/// Load the resources assigned to the final plugin or host library.
/// Ordinary Cargo builds return an error. Use `Package::from_dir` for local files.
#[cfg(not(forma_bundled))]
#[macro_export]
macro_rules! packaged {
    () => {
        ::core::result::Result::<$crate::Package, $crate::Error>::Err($crate::Error::Unavailable(
            "missing packaged resources; build with forma_tools::Bundle",
        ))
    };
}

#[cfg(test)]
mod tests {
    use super::Package;
    use crate::Error;

    #[test]
    fn client_resources_target_pumpkins_java_release() {
        use pumpkin_data::{game_version, packet::CURRENT_MC_VERSION};

        // Keep the standalone pack builder independent of the server crates.
        assert_eq!(
            forma_assets::MINECRAFT_VERSION,
            CURRENT_MC_VERSION.to_string()
        );
        assert_eq!(
            forma_assets::RESOURCE_PACK_FORMAT.map(i32::from),
            [
                game_version::RESOURCE_PACK_FORMAT_MAJOR,
                game_version::RESOURCE_PACK_FORMAT_MINOR,
            ]
        );
    }

    #[test]
    fn sharing_requires_the_same_pack_and_delivery() -> Result<(), Error> {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let bytes = crate::forma::assets::Atlas::default().index().encode()?;
        let owner = Package::new(&bytes, hash)?;
        let packs = crate::resources::Packs::new(&owner);
        let client = Package::shared(&hash.to_uppercase())?;
        assert!(owner.owns_runtime());
        assert!(!client.owns_runtime());
        assert!(packs.matches(&client));
        assert!(!packs.matches(&client.remote("https://example.org/pack.zip")?));
        assert!(!packs.matches(&Package::shared(&"0".repeat(40))?));
        for invalid in [
            "",
            &"1".repeat(39),
            &"非".repeat(14),
            &"g".repeat(40),
            &"+1".repeat(20),
        ] {
            assert!(matches!(
                Package::shared(invalid),
                Err(Error::InvalidInput(_))
            ));
        }
        Ok(())
    }

    #[test]
    fn from_dir_loads_packaged_files_and_rejects_missing_directory() {
        let dir = std::env::temp_dir().join(format!("forma-pkg-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(
            Package::from_dir(&dir),
            Err(Error::Unavailable(_))
        ));

        let mut atlas = crate::forma::assets::Atlas::default();
        let solid = crate::forma::drawing::Node::<()>::new("s").bg_rgb(0);
        crate::forma::drawing::NativeDialogFrame::compile(
            &crate::forma::drawing::Engine::default(),
            &mut atlas,
            solid,
        )
        .expect("compile");
        let index = atlas.index().encode().expect("encode index");

        std::fs::create_dir_all(&dir).expect("create temp dir");
        std::fs::write(dir.join("asset-lock.json"), &index).expect("write asset-lock");
        std::fs::write(
            dir.join("forma.zip.sha1"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .expect("write sha1");
        assert!(Package::from_dir(&dir).is_err());
        atlas
            .stage_hud_archive(&dir)
            .expect("stage")
            .publish()
            .expect("publish");
        Package::from_dir(&dir).expect("matching ZIP, index and hash");
        std::fs::write(dir.join("asset-lock.json"), b"{}").expect("replace index");
        assert!(Package::from_dir(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
