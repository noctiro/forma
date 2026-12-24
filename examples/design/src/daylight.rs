//! A custom design can reuse Forma and change just the switch gesture and button paint.
use forma::prelude::*;

const STRIPES: ImageRef = ImageRef::new("example:stripes", 8, 8);

pub struct Day;
impl Design for Day {
    type Base = Standard;
    fn switch<'a, M: 'static>(_: Ui<impl Design>, control: design::Switch<'a, M>) -> View<'a, M> {
        switch::drag(control, switch::indicator)
    }
}

pub fn system() -> DesignSystem<Day> {
    let hover = Background::Image(ImageSpec::new(STRIPES).fit(ImageFit::Fill));
    let light = Theme::light()
        .with_motion_for(
            forma::model::MotionRole::Interaction,
            Motion::ease_out_ms(100),
        )
        .with_style(
            ButtonStyle::default()
                .hovered(PaintPatch::default().background(hover).foreground(0xffffff))
                .pressed(
                    PaintPatch::default()
                        .background(0x263043)
                        .foreground(0xffffff),
                ),
        );
    design::standard(light).derive::<Day>()
}

#[cfg(all(feature = "build", not(target_arch = "wasm32")))]
pub fn register(app: forma::preview::Workbench) -> Result<forma::preview::Workbench, EngineError> {
    let pixels = (0..64)
        .flat_map(|i| {
            if (i + i / 8) % 4 == 0 {
                [32, 93, 109, 255]
            } else {
                [23, 72, 86, 255]
            }
        })
        .collect();
    app.image(&STRIPES, forma::drawing::Image::from_rgba(8, 8, pixels)?)
}
