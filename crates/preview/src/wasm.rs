/// Export a [`PreviewApp`](crate::PreviewApp) to the offline browser player.
///
/// Call `export_wasm!(App)` for an application that implements [`Default`].
/// Use `export_wasm!(Workbench, workbench)` for a fallible factory returning a
/// configured workbench. The macro generates the `PreviewWasm` bindings and
/// a startup function. The calling crate must depend on `wasm-bindgen` for
/// `wasm32-unknown-unknown`.
#[macro_export]
macro_rules! export_wasm {
    ($app:ty) => {
        $crate::export_wasm!($app, || Ok::<$app, String>(<$app>::default()));
    };
    ($app:ty, $factory:expr) => {
        #[wasm_bindgen::prelude::wasm_bindgen]
        /// Browser bindings for one interactive preview session.
        pub struct PreviewWasm($crate::PreviewSession<$app>);

        #[wasm_bindgen::prelude::wasm_bindgen(start)]
        /// Mount the workbench when the exported module starts.
        pub fn start_preview() {
            $crate::web::mount_offline(|bytes| PreviewWasm::new(bytes).map(|app| app.0));
        }

        #[wasm_bindgen::prelude::wasm_bindgen]
        impl PreviewWasm {
            #[wasm_bindgen::prelude::wasm_bindgen(constructor)]
            /// Decode the embedded bundle and create the application.
            ///
            /// # Errors
            ///
            /// Returns the bundle decoding error or application factory error.
            pub fn new(bundle: &[u8]) -> Result<Self, String> {
                let bundle = $crate::PreviewBundle::decode(bundle).map_err(|e| e.to_string())?;
                let app = ($factory)().map_err(|e| e.to_string())?;
                Ok(Self($crate::PreviewSession::with_app(app, bundle)))
            }

            /// Serialize the title and available views.
            ///
            /// # Errors
            ///
            /// Returns an error if the metadata cannot be encoded as JSON.
            pub fn info(&self) -> Result<String, String> {
                self.0.info()
            }

            /// Publish the next frame and return its JSON snapshot.
            ///
            /// # Errors
            ///
            /// Reports application, revision or encoding failures.
            pub fn render(&mut self) -> Result<String, String> {
                self.0.render()
            }

            /// Draw a logical rectangle into high-density RGBA bytes.
            ///
            /// # Errors
            ///
            /// Reports missing frames, invalid bounds or unresolved resources.
            pub fn pixels(
                &self,
                origin_x: i32,
                origin_y: i32,
                width: u16,
                height: u16,
            ) -> Result<Vec<u8>, String> {
                self.0.pixels(origin_x, origin_y, width, height)
            }

            /// Draw the full published surface as high-density RGBA bytes.
            ///
            /// # Errors
            ///
            /// Reports invalid bounds or unresolved drawing resources.
            pub fn pixels_hd(&self) -> Result<Vec<u8>, String> {
                self.0.pixels_hd()
            }

            /// Apply one JSON input request to this session.
            ///
            /// # Errors
            ///
            /// Rejects malformed requests and stale input, and propagates session errors.
            pub fn request(&mut self, json: &str) -> Result<Option<String>, String> {
                self.0.request(json).map_err(|error| error.to_string())
            }

            /// Export little-endian width and height followed by RGBA pixels.
            ///
            /// # Errors
            ///
            /// Reports unavailable downloads and application export failures.
            pub fn export_rgba(
                &self,
                id: &str,
                connection: u64,
                mount: u64,
                revision: u64,
            ) -> Result<Vec<u8>, String> {
                let window = self.0.window();
                if window.connection.0 != connection || window.mount.0 != mount {
                    return Err("stale download".into());
                }
                let Some((width, height, rgba)) = self.0.export_rgba(id, window, revision)? else {
                    return Err("export unavailable".into());
                };
                let mut out = Vec::with_capacity(4 + rgba.len());
                out.extend_from_slice(&width.to_le_bytes());
                out.extend_from_slice(&height.to_le_bytes());
                out.extend_from_slice(&rgba);
                Ok(out)
            }
        }
    };
}
