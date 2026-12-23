use crate::{FillRule, Path};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// An axis-aligned rectangle with exclusive right and bottom edges.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    /// Horizontal coordinate of the left edge.
    pub left: i32,
    /// Vertical coordinate of the top edge.
    pub top: i32,
    /// Horizontal extent in logical pixels.
    pub width: i32,
    /// Vertical extent in logical pixels.
    pub height: i32,
}

impl Rect {
    /// Construct a rectangle from its top-left origin and size.
    pub const fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }
    /// Return the exclusive right edge using saturating addition.
    pub fn right(self) -> i32 {
        self.left.saturating_add(self.width)
    }
    /// Return the exclusive bottom edge using saturating addition.
    pub fn bottom(self) -> i32 {
        self.top.saturating_add(self.height)
    }
    /// Test a point, including the top and left edges only.
    pub fn contains(self, horizontal: f64, vertical: f64) -> bool {
        (f64::from(self.left)..f64::from(self.right())).contains(&horizontal)
            && (f64::from(self.top)..f64::from(self.bottom())).contains(&vertical)
    }
    /// Return the smallest bounding rectangle enclosing both inputs.
    pub fn union(self, other: Self) -> Self {
        let left = self.left.min(other.left);
        let top = self.top.min(other.top);
        Self::new(
            left,
            top,
            self.right().max(other.right()).saturating_sub(left),
            self.bottom().max(other.bottom()).saturating_sub(top),
        )
    }
    /// Return the overlap, or `None` for disjoint or merely touching rectangles.
    pub fn intersect(self, other: Self) -> Option<Self> {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > left && bottom > top).then(|| Self::new(left, top, right - left, bottom - top))
    }
}

/// Outline used for hit testing and shape masks inside a local box.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// Cover the entire box.
    #[default]
    Rectangle,
    /// Center a circle whose diameter is the shorter side.
    Circle,
    /// A rectangle with independently rounded corners.
    Rounded(Corners),
    /// Close a sequence of local vertices and use even-odd containment.
    Polygon(Vec<[i16; 2]>),
    /// Use the nonzero winding rule on a shared path.
    Path(Arc<Path>),
}

impl From<Corners> for Shape {
    fn from(corners: Corners) -> Self {
        if corners == Corners::ZERO {
            Self::Rectangle
        } else {
            Self::Rounded(corners)
        }
    }
}

impl Shape {
    /// Create a rounded rectangle with the same radius at each corner.
    pub fn rounded(radius: u16) -> Self {
        Corners::uniform(radius).into()
    }

    /// Test a point already inside the box, relative to its top-left corner.
    pub fn covers(&self, bounds: Rect, [horizontal, vertical]: [f64; 2]) -> bool {
        let width = f64::from(bounds.width);
        let height = f64::from(bounds.height);
        match self {
            Self::Rectangle => true,
            Self::Circle => {
                (horizontal - width / 2.).powi(2) + (vertical - height / 2.).powi(2)
                    <= (width.min(height) / 2.).powi(2)
            }
            Self::Rounded(corners) => {
                let [left, right] = corners.horizontal_span(bounds, vertical);
                horizontal >= left && horizontal <= right
            }
            Self::Polygon(points) => points.iter().zip(points.iter().cycle().skip(1)).fold(
                false,
                |inside, (from, to)| {
                    let [left, top] = from.map(f64::from);
                    let [right, bottom] = to.map(f64::from);
                    inside
                        ^ ((top > vertical) != (bottom > vertical)
                            && horizontal
                                < (right - left) * (vertical - top) / (bottom - top) + left)
                },
            ),
            Self::Path(path) => path.contains_point([horizontal, vertical], FillRule::NonZero),
        }
    }
}

/// Spacing on the four edges of a box in logical pixels.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct Insets {
    /// Space above the box.
    pub top: u16,
    /// Space on the right.
    pub right: u16,
    /// Space below the box.
    pub bottom: u16,
    /// Space on the left.
    pub left: u16,
}

impl From<u16> for Insets {
    fn from(pixels: u16) -> Self {
        Self::all(pixels)
    }
}

impl Insets {
    /// No spacing on any edge.
    pub const ZERO: Self = Self::all(0);

    /// Apply the same distance to all four edges.
    pub const fn all(size: u16) -> Self {
        Self::new(size, size, size, size)
    }

    /// Set the left and right together, then the top and bottom together.
    pub const fn xy(horizontal: u16, vertical: u16) -> Self {
        Self::new(vertical, horizontal, vertical, horizontal)
    }

    /// Specify edges clockwise starting at the top.
    pub const fn new(top: u16, right: u16, bottom: u16, left: u16) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    /// Sum the left and right insets.
    pub const fn horizontal(self) -> i32 {
        self.left as i32 + self.right as i32
    }

    /// Sum the top and bottom insets.
    pub const fn vertical(self) -> i32 {
        self.top as i32 + self.bottom as i32
    }
}

/// Spacing between adjacent rows and columns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Gap {
    /// Vertical separation between rows.
    pub row: u16,
    /// Horizontal separation between columns.
    pub column: u16,
}

impl From<u16> for Gap {
    fn from(pixels: u16) -> Self {
        Self::all(pixels)
    }
}

impl Gap {
    /// Place adjacent children without a gap.
    pub const ZERO: Self = Self::all(0);

    /// Use the same spacing on both axes.
    pub const fn all(size: u16) -> Self {
        Self::new(size, size)
    }

    /// Set the row gap followed by the column gap.
    pub const fn new(row: u16, column: u16) -> Self {
        Self { row, column }
    }
}

/// Packed `0xAARRGGBB` color value.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Rgba(pub u32);

impl Rgba {
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self(0);
    /// Opaque white.
    pub const WHITE: Self = Self(0xffff_ffff);
    /// Opaque black.
    pub const BLACK: Self = Self(0xff00_0000);

    /// Build an opaque color from the low 24 RGB bits.
    pub const fn rgb(rgb: u32) -> Self {
        Self(0xff00_0000 | (rgb & 0x00ff_ffff))
    }

    #[expect(
        clippy::self_named_constructors,
        reason = "explicit RGBA constructor pairs with rgb"
    )]
    /// Combine the low 24 RGB bits with an alpha byte.
    pub const fn rgba(rgb: u32, alpha: u8) -> Self {
        Self(((alpha as u32) << 24) | (rgb & 0x00ff_ffff))
    }

    /// Extract the packed RGB channels without alpha.
    pub const fn rgb_bits(self) -> u32 {
        self.0 & 0x00ff_ffff
    }

    /// Return opacity from 0 (transparent) to 255 (opaque).
    pub const fn alpha(self) -> u8 {
        ((self.0 >> 24) & 0xff) as u8
    }

    /// Whether the alpha channel is zero.
    pub const fn is_transparent(self) -> bool {
        self.alpha() == 0
    }

    /// Replace alpha while preserving the RGB channels.
    #[must_use]
    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self::rgba(self.0, alpha)
    }

    /// Blend the RGB channels toward a color by a percentage, keeping this alpha.
    #[must_use]
    pub fn mix_rgb(self, color: u32, percent: u8) -> Self {
        let weight = u32::from(percent.min(100));
        let rgb = [0, 8, 16].into_iter().fold(0, |rgb, shift| {
            let from = (self.0 >> shift) & 255;
            let to = (color >> shift) & 255;
            rgb | ((from * (100 - weight) + to * weight) / 100) << shift
        });
        Self::rgba(rgb, self.alpha())
    }
}

/// Per-corner radii in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Corners {
    /// Radius at the upper left.
    pub top_left: u16,
    /// Radius at the upper right.
    pub top_right: u16,
    /// Radius at the lower right.
    pub bottom_right: u16,
    /// Radius at the lower left.
    pub bottom_left: u16,
}

impl Corners {
    /// Square corners.
    pub const ZERO: Self = Self::uniform(0);

    /// Set radii clockwise from the upper left.
    pub const fn new(top_left: u16, top_right: u16, bottom_right: u16, bottom_left: u16) -> Self {
        Self {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        }
    }

    /// Use one radius at every corner.
    pub const fn uniform(radius: u16) -> Self {
        Self::new(radius, radius, radius, radius)
    }

    /// Inclusive horizontal limits at a local y coordinate inside the rectangle.
    /// Uses the same radius clamp as the rounded drawing path.
    pub fn horizontal_span(self, bounds: Rect, y: f64) -> [f64; 2] {
        let height = f64::from(bounds.height);
        let limit = f64::from(bounds.width.min(bounds.height).max(0) / 2);
        let (left, right, depth) = if y < height / 2. {
            (self.top_left, self.top_right, y)
        } else {
            (self.bottom_left, self.bottom_right, height - y)
        };
        let inset = |radius: u16| {
            let r = f64::from(radius).min(limit);
            if depth >= r {
                0.
            } else {
                r - (depth * (2. * r - depth)).max(0.).sqrt()
            }
        };
        let start = inset(left);
        let end = if left == right { start } else { inset(right) };
        [start, f64::from(bounds.width) - end]
    }

    /// Return the common radius only when all four corners agree.
    pub const fn uniform_radius(self) -> Option<u16> {
        if self.top_left == self.top_right
            && self.top_right == self.bottom_right
            && self.bottom_right == self.bottom_left
        {
            Some(self.top_left)
        } else {
            None
        }
    }
}

impl forma_motion::Interpolate for Rect {
    fn mix(self, end: Self, progress: f64) -> Self {
        Self::new(
            self.left.mix(end.left, progress),
            self.top.mix(end.top, progress),
            self.width.mix(end.width, progress),
            self.height.mix(end.height, progress),
        )
    }
}
