use crate::{Engine, Measure};
use forma_model::{Align, EngineError, Layout, Node, Paint, Rect, Size, Style, TrackLimit};
use forma_projection::Constraint;
use std::collections::HashMap;

mod flex;
mod grid;

pub(super) const LIMIT: i32 = 16_777_216;

pub(super) struct Solver<'engine, 'registry> {
    pub engine: &'engine Engine<'registry>,
    widths: HashMap<(*const Node, bool), i32>,
    measures: HashMap<(*const Node, i32), Measure>,
    depth: u16,
}

pub(super) fn offset(align: Align, slack: i32) -> i32 {
    match align {
        Align::Center => slack / 2,
        Align::End => slack,
        _ => 0,
    }
}

fn length(size: Size, space: i32, natural: i32) -> i32 {
    match size {
        Size::Px(value) => value.into(),
        Size::BasisPoints(ratio) if space > 0 => {
            ((i64::from(space) * i64::from(ratio.min(10000)) + 5000) / 10000) as i32
        }
        Size::Percent(ratio) if space > 0 => (i64::from(space) * i64::from(ratio) / 100) as i32,
        Size::Fr(_) if space > 0 => space,
        Size::Fit(cap) => natural.min(cap.into()),
        Size::MinMax { min, max } => {
            let preferred = match max {
                TrackLimit::Px(cap) => natural.min(cap.into()),
                TrackLimit::Fr(_) if space > 0 => space,
                _ => natural,
            };
            preferred.max(min.into())
        }
        _ => natural,
    }
}

fn definite(size: Size, space: i32) -> bool {
    matches!(size, Size::Px(_))
        || (space > 0 && matches!(size, Size::Percent(_) | Size::BasisPoints(_) | Size::Fr(_)))
}

fn percentage(space: i32, fraction: u8, remainder: &mut i64) -> i32 {
    let scaled = i64::from(space) * i64::from(fraction) + *remainder;
    *remainder = scaled % 100;
    (scaled / 100) as i32
}

fn ratio(value: i32, numerator: u16, denominator: u16) -> Result<i32, EngineError> {
    if numerator == 0 || denominator == 0 {
        return Err(EngineError::Layout("zero aspect ratio".into()));
    }
    let scaled = (i64::from(value) * i64::from(numerator) + i64::from(denominator / 2))
        / i64::from(denominator);
    Ok(scaled.min(LIMIT.into()) as i32)
}

fn clamp_width(style: &Style, value: i32) -> i32 {
    value
        .min(style.constraints.max_width.map_or(LIMIT, i32::from))
        .max(style.constraints.min_width.into())
}

fn clamp_height(style: &Style, value: i32) -> i32 {
    value
        .min(style.constraints.max_height.map_or(LIMIT, i32::from))
        .max(style.constraints.min_height.into())
}

fn needs_layout_measurement(view: &Node) -> bool {
    !view.children.is_empty() || matches!(view.style.layout, Layout::Custom(_))
}

pub(super) fn flow_children(view: &Node) -> Vec<&Node> {
    view.children
        .iter()
        .filter(|child| child.style.in_flow())
        .collect()
}

impl<'engine, 'registry> Solver<'engine, 'registry> {
    pub fn new(engine: &'engine Engine<'registry>) -> Self {
        Self {
            engine,
            widths: HashMap::new(),
            measures: HashMap::new(),
            depth: 0,
        }
    }

    fn custom(&self, id: &str) -> Result<&dyn crate::CustomLayout, EngineError> {
        self.engine
            .custom
            .get(id)
            .copied()
            .ok_or_else(|| EngineError::Layout(id.into()))
    }

    fn intrinsic(&mut self, view: &Node, minimum: bool) -> Result<i32, EngineError> {
        let key = (std::ptr::from_ref(view), minimum);
        if let Some(width) = self.widths.get(&key) {
            return Ok(*width);
        }
        let style = &view.style;
        let padding = style.padding.horizontal();
        let mut width = 0;
        if let Some(Paint::Text(rich)) = &view.paint {
            let constraint = if minimum {
                Constraint::MinContent
            } else {
                Constraint::MaxContent
            };
            width = crate::rich::measure(self.engine, rich, &style.typography, constraint)?.width;
        } else if let Some(Paint::Image(spec)) = &view.paint {
            spec.validate()?;
            let [w, h] = spec.natural_size();
            width = match (view.style.width, view.style.height) {
                (Size::Auto, Size::Px(height)) if h > 0 && w > 0 => {
                    let inner = (i32::from(height) - view.style.padding.vertical()).max(0);
                    (i64::from(inner) * i64::from(w) / i64::from(h)).min(i64::from(LIMIT)) as i32
                }
                _ => w,
            };
        } else if let Some(Paint::StaticLayer(layer)) = &view.paint {
            width = layer.width.into();
        }
        if !needs_layout_measurement(view) {
            return Ok(width + padding);
        }
        if self.depth >= 128 || view.children.len() > 16384 {
            return Err(EngineError::Layout(view.key.clone()));
        }
        self.depth += 1;
        let children = flow_children(view);
        let gap = i32::from(style.gap.column);
        let inner = match &style.layout {
            Layout::Custom(id) => {
                self.custom(id)?
                    .measure(None, &children)?
                    .validate(id)?
                    .width
            }
            Layout::Grid(tracks)
            | Layout::Template {
                columns: tracks, ..
            } => self.grid_width(view, &children, tracks, minimum)?,
            layout => {
                let sum =
                    matches!(layout, Layout::Row) || (!minimum && matches!(layout, Layout::Flow));
                let mut extent: i32 = 0;
                for (index, child) in children.into_iter().enumerate() {
                    let mut size = self.content_width(child, minimum)?;
                    size += child.style.margin.horizontal();
                    extent = if sum {
                        extent.saturating_add(size + if index > 0 { gap } else { 0 })
                    } else {
                        extent.max(size)
                    };
                }
                extent
            }
        };
        self.depth -= 1;
        width = width.max(inner).min(LIMIT) + padding;
        self.widths.insert(key, width);
        Ok(width)
    }

    pub(crate) fn content_width(&mut self, view: &Node, minimum: bool) -> Result<i32, EngineError> {
        let style = &view.style;
        let natural = match (style.width, style.height, style.constraints.aspect_ratio) {
            (Size::Px(value), ..) => i32::from(value),
            (Size::Auto, Size::Px(height), Some((horizontal, vertical))) => {
                ratio(height.into(), horizontal, vertical)?
            }
            _ => self.intrinsic(
                view,
                style.width == Size::MinContent || (minimum && style.width != Size::MaxContent),
            )?,
        };
        Ok(clamp_width(style, length(style.width, 0, natural)))
    }

    fn width(&mut self, view: &Node, available: i32, stretch: bool) -> Result<i32, EngineError> {
        let style = &view.style;
        let available = available.max(0);
        if definite(style.width, available) {
            return Ok(clamp_width(style, length(style.width, available, 0)));
        }
        if style.width == Size::Auto
            && !(style.constraints.aspect_ratio.is_some() && matches!(style.height, Size::Px(_)))
            && (stretch
                || (!needs_layout_measurement(view)
                    && !matches!(
                        view.paint,
                        Some(
                            Paint::Text(_)
                                | Paint::Image(forma_model::ImageSpec { .. })
                                | Paint::StaticLayer(_)
                        )
                    )))
        {
            return Ok(clamp_width(style, available));
        }
        self.content_width(view, false)
    }

    fn measure_resolved(&mut self, view: &Node, width: i32) -> Result<Measure, EngineError> {
        let key = (std::ptr::from_ref(view), width);
        if let Some(metrics) = self.measures.get(&key) {
            return Ok(*metrics);
        }
        let style = &view.style;
        let pad_h = style.padding.horizontal();
        let pad_v = style.padding.vertical();
        let pad_top = i32::from(style.padding.top);
        let inner = (width - pad_h).max(0);
        let mut height = 0;
        let mut baseline = None;
        if let Some(Paint::Text(rich)) = &view.paint {
            let measured = crate::rich::measure(
                self.engine,
                rich,
                &style.typography,
                Constraint::Wrap(inner),
            )?;
            height = measured.height;
            baseline = measured.baseline;
        } else if let Some(Paint::Image(spec)) = &view.paint {
            spec.validate()?;
            let [nat_w, nat_h] = spec.natural_size();
            height = if inner > 0 && nat_w > 0 && inner != nat_w {
                (i64::from(nat_h) * i64::from(inner) / i64::from(nat_w)).max(1) as i32
            } else {
                nat_h
            };
        } else if let Some(Paint::StaticLayer(layer)) = &view.paint {
            height = layer.height.into();
        }
        let measure_layout = needs_layout_measurement(view);
        if measure_layout {
            if self.depth >= 128 || view.children.len() > 16384 {
                return Err(EngineError::Layout(view.key.clone()));
            }
            self.depth += 1;
            let children = flow_children(view);
            if let Layout::Custom(id) = &style.layout {
                let metrics = self
                    .custom(id)?
                    .measure(Some(inner), &children)?
                    .validate(id)?;
                height = height.max(metrics.height);
                baseline = baseline.or(metrics.baseline);
            } else {
                let positions = self.arrange(view, Rect::new(0, 0, inner, 0), &children)?;
                for (child, rect) in children.iter().zip(positions) {
                    height = height.max(
                        rect.bottom()
                            .saturating_add(i32::from(child.style.margin.bottom)),
                    );
                }
            }
            self.depth -= 1;
        }
        let metrics = Measure {
            width,
            height: height.min(LIMIT) + pad_v,
            baseline: baseline.map(|value| value.clamp(0, height) + pad_top),
        };
        if measure_layout {
            self.measures.insert(key, metrics);
        }
        Ok(metrics)
    }

    pub(crate) fn resolved_height(
        &mut self,
        view: &Node,
        available: i32,
        width: i32,
    ) -> Result<i32, EngineError> {
        let style = &view.style;
        let natural = if definite(style.height, available) {
            0
        } else if let (Size::Auto, Some((horizontal, vertical))) =
            (style.height, style.constraints.aspect_ratio)
        {
            ratio(width, vertical, horizontal)?
        } else {
            self.measure_resolved(view, width)?.height
        };
        Ok(clamp_height(
            style,
            length(style.height, available, natural),
        ))
    }

    pub fn absolute(
        &mut self,
        child: &Node,
        area: Rect,
        horizontal: i16,
        vertical: i16,
    ) -> Result<Rect, EngineError> {
        let width = self.width(child, area.width, false)?;
        Ok(Rect::new(
            area.left + i32::from(horizontal),
            area.top + i32::from(vertical),
            width,
            self.resolved_height(child.resolve(width), area.height, width)?,
        ))
    }

    pub fn arrange(
        &mut self,
        parent: &Node,
        area: Rect,
        children: &[&Node],
    ) -> Result<Vec<Rect>, EngineError> {
        let style = &parent.style;
        if children.is_empty() {
            return Ok(Vec::new());
        }
        if children.len() > 16384 || area.width > LIMIT || area.height > LIMIT {
            return Err(EngineError::Layout(parent.key.clone()));
        }
        let mut result = match &style.layout {
            Layout::Grid(tracks)
            | Layout::Template {
                columns: tracks, ..
            } => self.grid(parent, area, children, tracks)?,
            Layout::AutoGrid(minimum) => {
                let gap = i32::from(style.gap.column);
                let count =
                    ((area.width + gap) / (i32::from(*minimum) + gap).max(1)).max(1) as usize;
                let columns = count.min(children.len()).min(4096);
                self.grid(parent, area, children, &vec![Size::Fr(1); columns])?
            }
            Layout::Custom(id) => self.custom(id)?.arrange(area, children)?,
            Layout::Stack => children
                .iter()
                .map(|child| {
                    let margin_h = child.style.margin.horizontal();
                    let margin_v = child.style.margin.vertical();
                    let margin_l = i32::from(child.style.margin.left);
                    let margin_t = i32::from(child.style.margin.top);
                    let width = self.width(child, area.width - margin_h, false)?;
                    let height = self.resolved_height(child.resolve(width), area.height, width)?;
                    Ok(Rect::new(
                        area.left + margin_l + offset(style.align, area.width - width - margin_h),
                        area.top
                            + margin_t
                            + offset(style.justify, (area.height - height - margin_v).max(0)),
                        width,
                        height,
                    ))
                })
                .collect::<Result<Vec<_>, EngineError>>()?,
            Layout::Column | Layout::Row | Layout::Flow => self.flex(parent, area, children)?,
        };
        if result.len() != children.len() {
            return Err(EngineError::Layout(parent.key.clone()));
        }
        for bounds in &mut result {
            if style
                .direction
                .is_some_and(forma_model::LayoutDirection::is_rtl)
            {
                bounds.left = area
                    .left
                    .saturating_add(area.right().saturating_sub(bounds.right()));
            }
            if bounds.width < 0
                || bounds.height < 0
                || [bounds.left, bounds.top, bounds.width, bounds.height]
                    .into_iter()
                    .any(|value| value.unsigned_abs() > LIMIT as u32)
            {
                return Err(EngineError::Layout(parent.key.clone()));
            }
        }
        Ok(result)
    }
}
