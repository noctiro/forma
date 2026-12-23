//! A pixel request owns only immutable drawing data and the selected visual options.

use super::PreviewSession;
use crate::{
    PreviewApp, PreviewBundle, PreviewError, PreviewSurface, RasterOptions, Rasterizer,
    WORLD_ALPHA_CUTOFF,
    raster::{WorldFocus, canvas_len},
};
use forma_model::Rect;
use forma_render::{FlatMetrics, GlyphStream};
use std::sync::Arc;

/// Inspection options for one raster read. They never change a shared publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewRasterOptions {
    /// Highlight vector carrier cells.
    pub carrier_grid: bool,
    /// Apply the in-game world transparency threshold.
    pub world_alpha_cutoff: bool,
}
impl Default for PreviewRasterOptions {
    fn default() -> Self {
        Self {
            carrier_grid: false,
            world_alpha_cutoff: true,
        }
    }
}

#[derive(Clone)]
enum Drawing {
    Single(Arc<GlyphStream>),
    World(Arc<[Page]>),
}
#[derive(Clone)]
struct Page {
    rect: Rect,
    planes: Arc<[forma_render::WorldPlane]>,
    focus: Option<Arc<WorldFocus>>,
}

// A tab can finish reading the frame it received while the shared clock advances.
// This retains immutable drawing streams only, without bindings or application state.
#[derive(Clone)]
pub(crate) struct PixelSource {
    bundle: Arc<PreviewBundle>,
    drawing: Drawing,
    bounds: Option<Rect>,
    elapsed_secs: f64,
}

impl PixelSource {
    /// Narrow an immutable publication to one local panel coordinate system.
    pub(crate) fn panel(mut self, index: usize) -> Result<Self, String> {
        let Drawing::World(pages) = &self.drawing else {
            return Err("expected world".into());
        };
        let mut page = pages.get(index).ok_or("missing panel")?.clone();
        page.rect.left = 0;
        page.rect.top = 0;
        self.bounds = Some(page.rect);
        self.drawing = Drawing::World(Arc::new([page]));
        Ok(self)
    }

    pub(crate) fn request(
        &self,
        region: Rect,
        viewport: crate::PreviewViewport,
        settings: PreviewRasterOptions,
    ) -> Result<PixelRequest, String> {
        let canvas = self.bounds.unwrap_or_else(|| viewport.bounds());
        let size = canvas_len(canvas, region).map_err(|e| e.to_string())?;
        Ok(PixelRequest {
            bundle: Arc::clone(&self.bundle),
            drawing: self.drawing.clone(),
            canvas,
            region,
            size,
            options: RasterOptions {
                elapsed_secs: self.elapsed_secs,
                carrier_grid: settings.carrier_grid,
                alpha_cutoff: (matches!(self.drawing, Drawing::World(_))
                    && settings.world_alpha_cutoff)
                    .then_some(WORLD_ALPHA_CUTOFF),
            },
        })
    }
}

pub(crate) struct PixelRequest {
    bundle: Arc<PreviewBundle>,
    drawing: Drawing,
    canvas: Rect,
    pub(crate) region: Rect,
    options: RasterOptions,
    pub(crate) size: usize,
}

impl PixelRequest {
    fn render(&self) -> Result<Vec<u8>, PreviewError> {
        let mut image = vec![0; self.size];
        self.draw(self.region, &mut image)?;
        Ok(image)
    }

    pub(crate) fn draw(&self, region: Rect, image: &mut [u8]) -> Result<(), PreviewError> {
        let raster = Rasterizer::new(&self.bundle);
        match &self.drawing {
            Drawing::Single(stream) => raster.composite_stream_into(
                image,
                stream,
                self.canvas,
                region,
                FlatMetrics::Dialog.stride(),
                self.options,
            ),
            Drawing::World(pages) => {
                for page in pages.iter().filter(|p| p.rect.intersect(region).is_some()) {
                    let r = page.rect;
                    let local = Rect::new(
                        region.left - r.left,
                        region.top - r.top,
                        region.width,
                        region.height,
                    );
                    raster.composite_world_into(
                        image,
                        &page.planes,
                        Rect::new(0, 0, r.width, r.height),
                        local,
                        page.focus.as_deref(),
                        self.options,
                    )?;
                }
                Ok(())
            }
        }
    }
}

impl<A: PreviewApp> PreviewSession<A> {
    /// Render the entire published surface, or return an empty buffer for a form.
    ///
    /// # Errors
    ///
    /// Reports invalid bounds and unresolved drawing resources.
    pub fn pixels_hd(&self) -> Result<Vec<u8>, String> {
        let Some((mut width, mut height)) = self
            .published()
            .and_then(|frame| frame.surface.dimensions())
        else {
            return Ok(Vec::new());
        };
        if let Some(rect) = self.pixel_source()?.bounds {
            if i64::from(rect.width) * i64::from(rect.height) > 16_777_216 {
                return Err("large worlds require tiled pixel reads".into());
            }
            width = rect.width.try_into().map_err(|_| "use tiled pixel reads")?;
            height = rect
                .height
                .try_into()
                .map_err(|_| "use tiled pixel reads")?;
        }
        self.pixels(0, 0, width, height)
    }

    /// Render a logical region as tightly packed high-density RGBA bytes.
    ///
    /// # Errors
    ///
    /// Reports missing frames, invalid bounds and unresolved drawing resources.
    pub fn pixels(
        &self,
        x: impl Into<i32>,
        y: impl Into<i32>,
        width: u16,
        height: u16,
    ) -> Result<Vec<u8>, String> {
        self.pixel_request(Rect::new(x.into(), y.into(), width.into(), height.into()))?
            .render()
            .map_err(|error| error.to_string())
    }

    /// Render into a reusable RGBA slice, clearing the previous pixels first.
    ///
    /// Give the region in logical pixels. The slice must contain exactly
    /// `width * height * DENSITY * DENSITY * 4` bytes.
    ///
    /// # Errors
    ///
    /// A missing frame, invalid bounds or incorrect slice length leaves the
    /// destination untouched. A drawing error can leave a partial image.
    pub fn pixels_into(&self, region: Rect, image: &mut [u8]) -> Result<(), String> {
        self.viewport_pixels_into(
            region,
            image,
            crate::PreviewViewport::default(),
            PreviewRasterOptions::default(),
        )
    }
    /// Render a viewport region into a reusable output buffer.
    ///
    /// # Errors
    /// Returns an error for an invalid region, buffer size or missing frame.
    pub fn viewport_pixels_into(
        &self,
        region: Rect,
        image: &mut [u8],
        viewport: crate::PreviewViewport,
        options: PreviewRasterOptions,
    ) -> Result<(), String> {
        self.pane_pixels_into(false, region, image, viewport, options)
    }
    /// Read either side of the current comparison without switching focus.
    /// # Errors
    /// Rejects an absent pane, invalid dimensions and missing raster data.
    pub fn pane_pixels_into(
        &self,
        peer: bool,
        region: Rect,
        image: &mut [u8],
        viewport: crate::PreviewViewport,
        options: PreviewRasterOptions,
    ) -> Result<(), String> {
        self.read_pixels(&self.pane_source(peer)?, region, image, viewport, options)
    }

    /// Read one panel using its local logical coordinates and published panel index.
    /// # Errors
    /// Rejects missing panels and rectangles that extend into adjacent panels.
    pub fn panel_pixels_into(
        &self,
        peer: bool,
        panel: usize,
        region: Rect,
        image: &mut [u8],
        options: PreviewRasterOptions,
    ) -> Result<(), String> {
        self.read_pixels(
            &self.pane_source(peer)?.panel(panel)?,
            region,
            image,
            crate::PreviewViewport::default(),
            options,
        )
    }

    fn read_pixels(
        &self,
        source: &PixelSource,
        region: Rect,
        image: &mut [u8],
        viewport: crate::PreviewViewport,
        options: PreviewRasterOptions,
    ) -> Result<(), String> {
        let request = source.request(region, viewport, options)?;
        if image.len() != request.size {
            return Err(PreviewError::InvalidBounds.to_string());
        }
        image.fill(0);
        request
            .draw(region, image)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn pixel_request(&self, region: Rect) -> Result<PixelRequest, String> {
        self.pixel_source()?.request(
            region,
            crate::PreviewViewport::default(),
            PreviewRasterOptions::default(),
        )
    }

    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(crate) fn published_pixels(&self) -> Result<Option<PixelSource>, String> {
        if self
            .published()
            .is_some_and(|f| f.surface.dimensions().is_some())
        {
            self.pixel_source().map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn pixel_source(&self) -> Result<PixelSource, String> {
        self.pane_source(false)
    }

    pub(crate) fn pane_source(&self, peer: bool) -> Result<PixelSource, String> {
        let published = if peer {
            self.companion
                .as_ref()
                .filter(|c| c.publication == super::Publication::Ready)
                .and_then(|c| c.active.frame.as_deref())
        } else {
            self.published()
        }
        .ok_or("missing frame")?;
        let surface = &published.surface;
        let (width, height) = surface.dimensions().ok_or("missing frame")?;
        let mut bounds = (!matches!(surface, PreviewSurface::Screen(_) | PreviewSurface::Hud(_)))
            .then(|| Rect::new(0, 0, width.into(), height.into()));
        let drawing = match surface {
            PreviewSurface::Screen(frame) | PreviewSurface::Hud(frame) => {
                Drawing::Single(frame.shared_stream())
            }
            PreviewSurface::NativeDialog(frame) => Drawing::Single(frame.shared_stream()),
            PreviewSurface::World(world) => {
                let frame = world.active().ok_or("missing panel")?;
                let focus = Rasterizer::new(&self.bundle)
                    .prepare_focus(frame, published.world_hover)
                    .map_err(|error| error.to_string())?;
                let mut focus = focus.map(Arc::new);
                let mut pages = Vec::new();
                let mut width = 0;
                let mut height = 0;
                for (i, ([x, y, w, h], other)) in world.panels.iter().enumerate() {
                    let rect = Rect::new(*x, *y, *w, *h);
                    width = width.max(rect.left + rect.width);
                    height = height.max(rect.top + rect.height);
                    let current = i == world.selected;
                    pages.push(Page {
                        rect,
                        planes: if current { frame } else { other }.shared_planes(),
                        focus: if current { focus.take() } else { None },
                    });
                }
                bounds = Some(Rect::new(0, 0, width, height));
                Drawing::World(pages.into())
            }
            PreviewSurface::NativeForm(_) => return Err("missing frame".into()),
        };
        Ok(PixelSource {
            bundle: Arc::clone(&self.bundle),
            drawing,
            bounds,
            elapsed_secs: published.elapsed.as_secs_f64(),
        })
    }
}

#[cfg(all(test, feature = "build"))]
mod tests {
    use super::*;
    use crate::Workbench;
    use forma_model::{DENSITY, Node};

    #[test]
    fn failed_publication_preserves_the_raster_clock_until_retry() {
        let mut session = Workbench::new("Retry")
            .screen(
                "id",
                "Title",
                |_| Node::<()>::new("clock").size(10, 10),
                |_, ()| Ok(()),
            )
            .into_session()
            .unwrap();
        session.render().unwrap();
        let time = |s: &PreviewSession<Workbench>| {
            s.pixel_request(Rect::new(0, 0, 1, 1))
                .unwrap()
                .options
                .elapsed_secs
        };
        let initial = time(&session);
        // Force the wire encoder to reject the candidate after drawing succeeds.
        let revision = session.revision;
        session.revision.interaction = u64::from(u32::MAX) + 1;
        session.advance(250).unwrap();
        assert_eq!(session.render().unwrap_err(), "input generation exhausted");
        assert_eq!(time(&session).to_bits(), initial.to_bits());
        session.revision = revision;
        session.render().unwrap();
        assert!((time(&session) - initial - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn reconciled_canvas_uses_the_current_environment() {
        let mut session = Workbench::new("Motion")
            .screen(
                "id",
                "Title",
                |_| Node::<()>::new("same").size(10, 10),
                |_, _| Ok(()),
            )
            .into_session()
            .unwrap();
        for reduced in [false, true, false, true] {
            session.reduce_motion(reduced);
            session.render().unwrap();
            let Some(PreviewSurface::Screen(frame)) = session.active.surface() else {
                panic!("expected screen")
            };
            assert_eq!(frame.motion.reduced, reduced);
        }
    }

    #[test]
    fn captured_world_focus_survives_hover_changes_across_bands() {
        let mut session = Workbench::new("Focus")
            .world(
                "board",
                "Board",
                |_| {
                    forma_runtime::world::panel_with(
                        forma_model::View::from_node(
                            Node::stack("root")
                                .child(Node::new("control").at(20, 15).size(42, 30).on_click(())),
                        ),
                        forma_runtime::world::PanelOptions::new().resolution([100, 60]),
                    )
                },
                |_, _| Ok(()),
            )
            .into_session()
            .unwrap();
        let mut state: serde_json::Value =
            serde_json::from_str(&session.render().unwrap()).unwrap();
        let generation = serde_json::from_value(state["generation"].take()).unwrap();
        session
            .set_world_hover(generation, Some(crate::WorldHover::Control(0)))
            .unwrap();
        let request = session.pixel_request(Rect::new(0, 0, 100, 60)).unwrap();
        let expected = session.pixels_hd().unwrap();
        session.set_world_hover(generation, None).unwrap();
        assert!(session.pixels_hd().unwrap() != expected);
        let mut bands = vec![0; request.size];
        for (index, band) in bands.chunks_exact_mut(request.size / 2).enumerate() {
            request
                .draw(Rect::new(0, index as i32 * 30, 100, 30), band)
                .unwrap();
            assert!(band.iter().any(|&value| value != 0));
        }
        assert!(bands == expected);
    }

    #[test]
    fn borrowed_output_clears_old_pixels_and_rejects_bad_destinations_before_writing() {
        let mut session = Workbench::new("Borrowed")
            .hud(
                "hud",
                "HUD",
                forma_render::HudPlacement {
                    anchor: forma_render::Anchor::TopLeft,
                    ..Default::default()
                },
                |_| Node::new("tile").size(9, 7).bg_rgb(0x123456),
            )
            .world(
                "world",
                "World",
                |_| {
                    forma_runtime::world::panel_with(
                        forma_model::View::from_node(Node::new("empty")),
                        forma_runtime::world::PanelOptions::new().resolution([64, 48]),
                    )
                },
                |_, (): ()| Ok(()),
            )
            .into_session()
            .unwrap();
        let region = Rect::new(2, 1, 20, 12);
        let mut dst = vec![77; 20 * 12 * usize::from(DENSITY).pow(2) * 4];
        assert!(session.pixels_into(region, &mut dst).is_err());
        session.render().unwrap();
        for invalid in [
            Rect::new(-1, 0, 20, 12),
            Rect::new(0, 0, 0, 12),
            Rect::new(0, 0, i32::MAX, i32::MAX),
        ] {
            assert!(session.pixels_into(invalid, &mut dst).is_err());
        }
        assert!(session.pixels_into(region, &mut dst[1..]).is_err());
        assert!(dst.iter().all(|&b| b == 77));
        session.pixels_into(region, &mut dst).unwrap();
        assert_eq!(dst, session.pixels(2, 1, 20, 12).unwrap());
        assert!(dst.iter().any(|&b| b != 0));
        session.open(1).unwrap();
        session.render().unwrap();
        session.pixels_into(region, &mut dst).unwrap();
        assert!(dst.iter().all(|&b| b == 0));
    }
}
