//! One nine-slice frame shared by all gallery pages and the backdrop shader.
use forma::prelude::*;

#[derive(Clone, Default)]
pub struct Translucent(pub bool);

const PANEL: Rect = Rect::new(20, 18, 920, 504);
const RADIUS: u16 = 30;

pub fn panel<M: 'static>() -> View<'static, M> {
    stack([])
        .size(PANEL.width as u16, PANEL.height as u16)
        .at(PANEL.left as i16, PANEL.top as i16)
        .background(design::liquid_glass::backdrop())
}

pub const BACKDROP: forma::post::PostEffect = forma::post::PostEffect::new("design:glass", |fx| {
    use forma::post::{Blur, Mask, Pass};
    let mask = Mask::default().union(PANEL, RADIUS.into());
    let soft = fx.source().blur(Blur::new(3.230_769).resolution(480, 270));
    fx.pass(
        Pass::new("glass", include_str!("glass.fsh"))
            .linear("In", fx.source())
            .linear("Blur", soft)
            .regions(mask),
    )
});
