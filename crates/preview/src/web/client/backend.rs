//! The event loop owns one backend. Live frames come from HTTP, exported
//! workbenches call the linked project directly, without a JS session proxy.
use super::data::{Info, Snapshot};
use crate::{
    PreviewApp, PreviewDownload, PreviewRasterOptions, PreviewSession, PreviewViewport,
    protocol::InputRequest,
};
use forma_model::Rect;
use forma_render::Damage;
use leptos::prelude::*;
use wasm_bindgen::{Clamped, JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlAnchorElement, HtmlCanvasElement, ImageData};

pub(super) struct Initial {
    pub entry: Option<usize>,
    pub reduced: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Display {
    pub viewport: PreviewViewport,
    pub options: PreviewRasterOptions,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("The preview changed. Refreshing the frame.")]
    Conflict,
    #[error("{0}")]
    Failed(String),
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

pub(super) trait Backend: 'static {
    const LIVE: bool;
    fn client(&self) -> u64;
    async fn info(&self) -> Result<Info, String>;
    async fn render(&mut self, initial: Option<Initial>) -> Result<String, String>;
    async fn input(&mut self, input: InputRequest, elapsed: u32) -> Result<Option<String>, Error>;
    async fn pixels(
        &mut self,
        peer: bool,
        panel: Option<usize>,
        area: Rect,
        density: u32,
        display: Display,
        visual_revision: u64,
    ) -> Result<ImageData, Error>;
    async fn export(&self, id: &str, snapshot: &Snapshot) -> Result<ImageData, Error>;
}

pub(super) struct Offline<A: PreviewApp> {
    pub session: PreviewSession<A>,
    pub buffer: Vec<u8>,
}

impl<A: PreviewApp> Backend for Offline<A> {
    const LIVE: bool = false;
    fn client(&self) -> u64 {
        0
    }

    async fn info(&self) -> Result<Info, String> {
        Ok(self.session.describe())
    }
    async fn render(&mut self, initial: Option<Initial>) -> Result<String, String> {
        if let Some(initial) = initial {
            if let Some(index) = initial.entry {
                self.session.open(index)?;
            }
            self.session.reduce_motion(initial.reduced);
        }
        self.session.render()
    }
    async fn input(&mut self, input: InputRequest, elapsed: u32) -> Result<Option<String>, Error> {
        let sampled = self.session.sample_input_time(elapsed)?;
        let frame = self
            .session
            .apply_request(input)
            .map_err(|error| match error {
                crate::RequestError::Conflict => Error::Conflict,
                error => Error::Failed(error.to_string()),
            })?;
        Ok(frame.or(sampled))
    }

    async fn pixels(
        &mut self,
        peer: bool,
        panel: Option<usize>,
        area: Rect,
        density: u32,
        display: Display,
        _visual_revision: u64,
    ) -> Result<ImageData, Error> {
        let w = area.width as u32 * density;
        let h = area.height as u32 * density;
        let size = w
            .checked_mul(h)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::Failed("invalid region".into()))?;
        self.buffer.resize(size as usize, 0);
        if let Some(panel) = panel {
            self.session
                .panel_pixels_into(peer, panel, area, &mut self.buffer, display.options)?;
        } else {
            self.session.pane_pixels_into(
                peer,
                area,
                &mut self.buffer,
                display.viewport,
                display.options,
            )?;
        }
        ImageData::new_with_u8_clamped_array_and_sh(Clamped(&self.buffer), w, h)
            .map_err(|e| Error::Failed(js_error(&e)))
    }

    async fn export(&self, id: &str, snapshot: &Snapshot) -> Result<ImageData, Error> {
        let (w, h, bytes) = self
            .session
            .export_rgba(id, snapshot.window_id(), snapshot.visual_revision)?
            .ok_or_else(|| Error::Failed("export unavailable".into()))?;
        ImageData::new_with_u8_clamped_array_and_sh(Clamped(&bytes), w.into(), h.into())
            .map_err(|e| Error::Failed(js_error(&e)))
    }
}

pub(super) fn js_error(error: &JsValue) -> String {
    // Debug formatting includes the stack. Offline frames can contain the
    // entire embedded WASM data URL, making the retry UI unusable.
    error
        .dyn_ref::<web_sys::js_sys::Error>()
        .map(|error| String::from(error.message()))
        .or_else(|| error.as_string())
        .unwrap_or_else(|| "Browser operation failed".into())
}

#[cfg(feature = "server")]
pub(super) use http::Live;

#[cfg(feature = "server")]
mod http {
    use super::super::parse;
    use super::*;
    use gloo_net::http::{Request as Http, Response};
    use js_sys::Uint8ClampedArray;
    use wasm_bindgen_futures::JsFuture;

    pub(in super::super) struct Live(u64);

    impl Live {
        pub fn new() -> Self {
            // A routing ID scoped to this document, including duplicated tabs.
            Self(1 + (js_sys::Math::random() * 9_007_199_254_740_990.) as u64)
        }
    }

    async fn checked(response: Result<Response, gloo_net::Error>) -> Result<Response, Error> {
        let response = response.map_err(|e| e.to_string())?;
        if response.status() == 409 {
            Err(Error::Conflict)
        } else if response.ok() {
            Ok(response)
        } else {
            let text = response
                .text()
                .await
                .unwrap_or_else(|_| response.status_text());
            Err(Error::Failed(
                serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|value| value["error"].as_str().map(str::to_owned))
                    .unwrap_or(text),
            ))
        }
    }

    async fn body(response: Result<Response, gloo_net::Error>) -> Result<String, String> {
        checked(response)
            .await
            .map_err(|e| e.to_string())?
            .text()
            .await
            .map_err(|e| e.to_string())
    }

    async fn bytes(path: &str) -> Result<JsValue, Error> {
        let response: web_sys::Response = checked(Http::get(path).send().await).await?.into();
        JsFuture::from(response.array_buffer().map_err(|e| js_error(&e))?)
            .await
            .map_err(|e| Error::Failed(js_error(&e)))
    }

    impl Backend for Live {
        const LIVE: bool = true;

        fn client(&self) -> u64 {
            self.0
        }

        async fn info(&self) -> Result<Info, String> {
            parse(&body(Http::get("/api/info").send().await).await?)
        }

        async fn render(&mut self, initial: Option<Initial>) -> Result<String, String> {
            let mut request = Http::post("/api/render").query([("client", self.0.to_string())]);
            if let Some(initial) = initial {
                request = request.query([("motion", u8::from(initial.reduced).to_string())]);
                if let Some(index) = initial.entry {
                    request = request.query([("entry", index.to_string())]);
                }
            }
            body(request.send().await).await
        }

        async fn input(
            &mut self,
            input: InputRequest,
            _elapsed: u32,
        ) -> Result<Option<String>, Error> {
            let json = serde_json::to_string(&input).map_err(|e| e.to_string())?;
            let request = Http::post("/api/input")
                .header("Content-Type", "application/json")
                .body(json)
                .map_err(|e| e.to_string())?;
            let response = checked(request.send().await).await?;
            if response.status() == 204 {
                return Ok(None);
            }
            Ok(Some(response.text().await.map_err(|e| e.to_string())?))
        }

        async fn pixels(
            &mut self,
            peer: bool,
            panel: Option<usize>,
            area: Rect,
            density: u32,
            display: Display,
            visual_revision: u64,
        ) -> Result<ImageData, Error> {
            let Rect {
                left,
                top,
                width,
                height,
            } = area;
            let suffix = panel.map(|i| format!("&panel={i}")).unwrap_or_default();
            let buffer = bytes(&format!(
                "/api/pixels?x={left}&y={top}&w={width}&h={height}&viewport={}&visualRevision={visual_revision}&client={}&grid={}&cutoff={}&peer={}{suffix}",
                display.viewport.label(), self.0, u8::from(display.options.carrier_grid), u8::from(display.options.world_alpha_cutoff), u8::from(peer),
            ))
            .await?;
            // ImageData can hold a view of the fetch buffer. Do not copy into WASM.
            ImageData::new_with_js_u8_clamped_array_and_sh(
                &Uint8ClampedArray::new(&buffer),
                width as u32 * density,
                height as u32 * density,
            )
            .map_err(|e| Error::Failed(js_error(&e)))
        }

        async fn export(&self, id: &str, snapshot: &Snapshot) -> Result<ImageData, Error> {
            let buffer = bytes(&format!(
                "/api/export?id={}&connection={}&mount={}&visualRevision={}",
                js_sys::encode_uri_component(id),
                snapshot.connection,
                snapshot.mount,
                snapshot.visual_revision
            ))
            .await?;
            let data = Uint8ClampedArray::new(&buffer);
            if data.length() < 4 {
                return Err(Error::Failed("missing image dimensions".into()));
            }
            let w = u16::from_le_bytes([data.get_index(0), data.get_index(1)]);
            let h = u16::from_le_bytes([data.get_index(2), data.get_index(3)]);
            ImageData::new_with_js_u8_clamped_array_and_sh(
                &data.subarray(4, data.length()),
                w.into(),
                h.into(),
            )
            .map_err(|e| Error::Failed(js_error(&e)))
        }
    }
}

pub(super) fn context(canvas: &HtmlCanvasElement) -> Result<CanvasRenderingContext2d, String> {
    canvas
        .get_context("2d")
        .map_err(|e| js_error(&e))?
        .and_then(|ctx| ctx.dyn_into().ok())
        .ok_or_else(|| "Canvas unavailable".into())
}

// A world has no contiguous browser image. Each tile owns a copy because
// the offline backend reuses its scratch buffer on the next pixel read.
#[derive(Clone)]
pub(super) struct Tile {
    pub area: Rect,
    pub image: HtmlCanvasElement,
}
type Tiles = (forma_runtime::WindowId, u64, Display, Vec<Tile>);
thread_local! {
    static PANES: std::cell::RefCell<[Option<Tiles>; 2]> = const { std::cell::RefCell::new([None, None]) };
}

pub(super) fn tiles(peer: bool, snapshot: &Snapshot) -> Result<Vec<Tile>, String> {
    PANES.with_borrow(|panes| {
        panes[usize::from(peer)]
            .as_ref()
            .filter(|(id, rev, _, _)| {
                *id == snapshot.window_id() && *rev == snapshot.visual_revision
            })
            .map(|(_, _, _, tiles)| tiles.clone())
            .ok_or_else(|| "Stale world tiles".into())
    })
}

async fn paint_world(
    backend: &mut impl Backend,
    snapshot: &Snapshot,
    scene: &crate::WorldScene,
    display: Display,
    peer: bool,
    force: bool,
    scale: u32,
) -> Result<(), Error> {
    let index = usize::from(peer);
    let old = PANES.with_borrow(|panes| {
        panes[index]
            .as_ref()
            .filter(|(id, rev, options, _)| {
                !force
                    && *id == snapshot.window_id()
                    && *rev == snapshot.base_visual_revision
                    && *options == display
            })
            .map(|(_, _, _, tiles)| tiles.clone())
            .unwrap_or_default()
    });
    let step = (1024 / scale) as i32;
    let mut tiles = Vec::new();
    for (panel, [x, y, w, h]) in scene.panels().enumerate() {
        for top in (y..y + h).step_by(step as usize) {
            for left in (x..x + w).step_by(step as usize) {
                let area = Rect::new(left, top, step.min(x + w - left), step.min(y + h - top));
                let dirty = match &snapshot.damage {
                    Damage::Full => true,
                    Damage::None => false,
                    Damage::Regions(regions) => regions.iter().any(|r| r.intersect(area).is_some()),
                };
                if !dirty && let Some(tile) = old.get(tiles.len()).filter(|t| t.area == area) {
                    tiles.push(tile.clone());
                    continue;
                }
                let image = document()
                    .create_element("canvas")
                    .map_err(|e| js_error(&e))?
                    .unchecked_into::<HtmlCanvasElement>();
                image.set_width(area.width as u32 * scale);
                image.set_height(area.height as u32 * scale);
                let context = context(&image)?;
                let pixels = backend
                    .pixels(
                        peer,
                        Some(panel),
                        Rect::new(left - x, top - y, area.width, area.height),
                        scale,
                        display,
                        snapshot.visual_revision,
                    )
                    .await?;
                context
                    .put_image_data(&pixels, 0., 0.)
                    .map_err(|e| js_error(&e))?;
                tiles.push(Tile { area, image });
            }
        }
    }
    PANES.with_borrow_mut(|panes| {
        panes[index] = Some((
            snapshot.window_id(),
            snapshot.visual_revision,
            display,
            tiles,
        ))
    });
    Ok(())
}

// Only the front canvas belongs to the document. The spare is one publication
// behind it, so an incremental paint first repairs just the last damage.
#[derive(Default)]
pub(super) struct Painter {
    other: Option<Box<Painter>>,
    spare: Option<HtmlCanvasElement>,
    dirty: Vec<Rect>,
    painted: Option<(forma_runtime::WindowId, u64, Display)>,
}

impl Painter {
    pub async fn paint(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        force: bool,
        display: Display,
        delivery: RwSignal<super::runtime::Delivery>,
    ) -> Result<(), Error> {
        self.paint_pane(backend, snapshot, force, display, delivery, false)
            .await?;
        if let Some(peer) = &snapshot.peer {
            let other = self.other.get_or_insert_with(Default::default);
            other
                .paint_pane(backend, peer, force, display, delivery, true)
                .await?;
        } else {
            self.other = None;
            PANES.with_borrow_mut(|panes| panes[1] = None);
        }
        Ok(())
    }

    async fn paint_pane(
        &mut self,
        backend: &mut impl Backend,
        snapshot: &Snapshot,
        force: bool,
        display: Display,
        delivery: RwSignal<super::runtime::Delivery>,
        peer: bool,
    ) -> Result<(), Error> {
        if let Some(scene) = &snapshot.world {
            self.painted = None;
            return paint_world(
                backend,
                snapshot,
                scene,
                display,
                peer,
                force,
                u32::from(forma_model::DENSITY),
            )
            .await;
        }
        PANES.with_borrow_mut(|panes| panes[usize::from(peer)] = None);
        let image = if peer { "peer-image" } else { "image" };
        let Some(frame) = &snapshot.frame else {
            self.painted = None;
            return Ok(());
        };
        let canvas = super::element::<HtmlCanvasElement>(image)
            .ok_or_else(|| Error::Failed("missing canvas".into()))?;
        let viewport = display.viewport;
        let uses_canvas = snapshot.presentation.uses_canvas();
        let screen = if uses_canvas {
            viewport.bounds()
        } else {
            frame.bounds()
        };
        let scale = u32::from(frame.density);
        let (w, h) = (screen.width as u32 * scale, screen.height as u32 * scale);
        let full = [screen];
        let repaint = force
            || self.painted != Some((snapshot.window_id(), snapshot.base_visual_revision, display))
            || (canvas.width(), canvas.height()) != (w, h);
        let regions: &[Rect] = match &snapshot.damage {
            _ if repaint => &full,
            Damage::Full => &full,
            Damage::Regions(areas) => areas,
            Damage::None => &[],
        };
        if !regions.is_empty() {
            let missing = self.spare.is_none();
            let stage = match self.spare.take() {
                Some(canvas) => canvas,
                None => {
                    let canvas = document()
                        .create_element("canvas")
                        .map_err(|e| js_error(&e))?
                        .unchecked_into::<HtmlCanvasElement>();
                    canvas.set_id(image);
                    canvas
                }
            };
            let resize = (stage.width(), stage.height()) != (w, h);
            if resize {
                stage.set_width(w);
                stage.set_height(h);
            }
            let context = context(&stage)?;
            if regions != full {
                // A brand-new spare or a discarded, failed draw has no base.
                if resize || missing {
                    context.clear_rect(0., 0., w.into(), h.into());
                    context
                        .draw_image_with_html_canvas_element(&canvas, 0., 0.)
                        .map_err(|e| js_error(&e))?;
                } else {
                    for area in &self.dirty {
                        let [x, y, w, h] = [area.left, area.top, area.width, area.height]
                            .map(|v| f64::from(v) * f64::from(scale));
                        context.clear_rect(x, y, w, h);
                        context.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                            &canvas, x, y, w, h, x, y, w, h,
                        ).map_err(|e| js_error(&e))?;
                    }
                }
            }
            self.dirty.clear();
            for &area in regions {
                let area = if uses_canvas && area != screen && viewport != PreviewViewport::Wide {
                    viewport.damage(area)
                } else {
                    area
                };
                let pixels = backend
                    .pixels(peer, None, area, scale, display, snapshot.visual_revision)
                    .await?;
                // Offline ImageData borrows the scratch buffer until the next read.
                context
                    .put_image_data(
                        &pixels,
                        f64::from(area.left) * f64::from(scale),
                        f64::from(area.top) * f64::from(scale),
                    )
                    .map_err(|e| js_error(&e))?;
                self.dirty.push(area);
            }
            if delivery.get_untracked().failed() {
                return Ok(());
            }
            let raster = canvas
                .parent_element()
                .ok_or_else(|| Error::Failed("missing raster".into()))?;
            raster.replace_children_with_node_1(&stage);
            self.spare = Some(canvas);
        }
        self.painted = Some((snapshot.window_id(), snapshot.visual_revision, display));
        Ok(())
    }
}

pub(super) async fn download(
    backend: &impl Backend,
    item: &PreviewDownload,
    snapshot: &Snapshot,
) -> Result<(), Error> {
    let pixels = backend.export(&item.id, snapshot).await?;
    let canvas = document()
        .create_element("canvas")
        .map_err(|e| js_error(&e))?
        .unchecked_into::<HtmlCanvasElement>();
    canvas.set_width(pixels.width());
    canvas.set_height(pixels.height());
    context(&canvas)?
        .put_image_data(&pixels, 0., 0.)
        .map_err(|e| js_error(&e))?;
    let link = document()
        .create_element("a")
        .map_err(|e| js_error(&e))?
        .unchecked_into::<HtmlAnchorElement>();
    link.set_download(&item.filename);
    link.set_href(&canvas.to_data_url().map_err(|e| js_error(&e))?);
    link.click();
    Ok(())
}
