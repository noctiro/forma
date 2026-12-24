# Component gallery

Run `cargo run -p forma-design -- preview`. Select a design at the top of the gallery. The current tab and the control values stay in place, so you can compare the same widgets across designs. Each preview player has independent values. The controls along the bottom let you test reduced motion and high contrast.

![Interactive control samples](../../docs/screenshots/design.png)

| Tab | What to try |
| --- | --- |
| Controls | Press the **More** icon, toggle the switch and checkbox, move the slider, adjust the stepper and select a picker option. |
| Collections | Scroll the list, select an item, expand the accordion and inspect the table. |
| Feedback | Adjust the progress indicators, compare alerts, open the dialog and toggle a toast. |

The dialog and toast appear immediately to keep the gallery within the HUD drawing budget. Switches, tabs and progress indicators follow the active motion settings.

## One set of controls

[The gallery](src/gallery.rs) uses the same `ui.switch` and `ui.picker` calls for every design. [The program](src/lib.rs) registers the designs and selects one for each player. [The model](src/model.rs) stores the sample values. **Reset** restores their defaults and keeps the current tab and design.

| Design | Switch | Picker |
| --- | --- | --- |
| Forma | Click | Inline list |
| Daylight | Click or drag | Inline list |
| Material | Click or drag | Connected button group |
| Liquid Glass | Click or drag | Popup menu |

[Daylight](src/daylight.rs) shows how to derive a custom design from Forma. It adds switch dragging and a hover texture. Hover over **Secondary** to see the texture.

## Material

Select **Material** and toggle **Dark theme** to compare the two [built-in palettes](../../crates/forma/src/theme/material.rs).

Try pressing a button, toggling the switch and dragging the slider to its limits. The [Material 3 Expressive group](https://m3.material.io/components/button-groups/specs) uses smaller inner corners. The [slider](https://m3.material.io/components/sliders/specs) has a narrow vertical handle, a gap and an end marker. The loading sample cycles through seven original silhouettes inspired by the [Material loading indicator](https://m3.material.io/components/loading-indicator/guidelines).

![Material component samples](../../docs/screenshots/material.png)

In **Collections**, select a middle row and compare its corners with the ends of the [list](https://m3.material.io/components/lists/specs). Open a [dialog](https://m3.material.io/components/dialogs/specs) with **More** to see the raised surface and trailing text actions.

![Material list, disclosure and table](../../docs/screenshots/material-collections.png)

## Liquid Glass

Select **Liquid Glass** and choose **Depth test** under **Backdrop** in the workbench. The gallery adds a [background shader](src/glass.fsh) behind the [built-in controls](../../crates/forma/src/theme/liquid_glass/mod.rs). **Reduce transparency** and **High contrast** disable the background effect.

Hold the switch or slider to see the handle change. The active segment uses the same moving lens as the tabs. The menu marks the current choice with a leading check. These controls follow Apple’s [interaction guidance](https://developer.apple.com/videos/play/wwdc2025/323/) and [menu conventions](https://developer.apple.com/design/human-interface-guidelines/menus). Forma approximates the optics with precomputed highlights and transparency. The gallery shader samples the background behind the panel.

![Liquid Glass component samples](../../docs/screenshots/liquid-glass.png)

The [gallery pane](src/glass.rs) uses `liquid_glass::backdrop()`. Menus, dialogs and toasts use a denser [material](https://developer.apple.com/design/human-interface-guidelines/materials) to keep text legible over the controls. Open **More** to compare the [alert actions](https://developer.apple.com/design/human-interface-guidelines/alerts), then try the same dialog with **Reduce transparency** enabled.

![Liquid Glass dialog with cancel and confirm actions](../../docs/screenshots/liquid-glass-dialog.png)

## Offline preview and Pumpkin

```sh
cargo run -p forma-design -- check --full
cargo xtask dist design
```

Open `dist/design/index.html` or [install the bundle](../../docs/plugin.md#build-and-install-a-bundle) from the same directory. Use `/design` to open the gallery. The [plugin](src/plugin.rs) keeps each player's values until disconnect.

See the [design guide](../../crates/forma/guide/components.md#let-a-design-choose-the-interaction) and [theme guide](../../crates/forma/guide/layout.md#style-a-component). The bundled Noto Sans SC font uses the [SIL Open Font License](fonts/OFL.txt).
