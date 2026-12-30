# Quickstart

Build a settings panel with one switch and one button. This is a local UI example. Your system audio stays unchanged.

## 1. Run it

Install [rustup](https://rustup.rs/) if needed. Run this command in `examples/quickstart`. You only need Rust and a browser.

```sh
cargo run -- preview
```

From the repository root, run `cargo run -p forma-quickstart -- preview`.

For an offline copy, run `cargo run -- export-html` here and open `dist/quickstart/index.html` at the repository root. [Build the complete example](../../docs/preview.md#build-all-examples) with `cargo xtask dist quickstart` to include the resource pack.

Open [127.0.0.1:4173](http://127.0.0.1:4173). In the **Audio** card, turn on **Mute music**. **Reset** becomes available. Click it to turn the switch off.

Press **Ctrl+C** in the terminal to stop the preview. If the port is busy, [choose another port](../../docs/preview.md#run-a-preview).

## 2. Follow one click

Open [`src/audio.rs`](src/audio.rs). The panel uses one boolean, `muted`. It starts as `false`.

1. `view` passes the current value to `ui.switch("Mute music", *muted, Msg::SetMuted)`.
2. Turning the switch on sends `Msg::SetMuted(true)`. The `update` function calls `muted.set(true)` on the transaction.
3. Forma runs `view` again. Now `.enabled(*muted)` enables **Reset**.
4. Clicking **Reset** sends `Msg::Reset`. The same `update` function sets `muted` back to `false`.

The last function, `program()`, calls `Program::new(|| false, update)` to connect the initial value and update function. Inside the standard design, `app.screen("audio", move |muted| view(ui, muted))` passes a `Read<'_, bool>` to the view. Reading `*muted` subscribes the panel to this single setting. Setting the same value again leaves the panel idle.

## 3. Make a change

In `view`, change `.gap(16)` to `.gap(24)`. Save the file, stop the preview and run the same command again. The controls should be farther apart. The switch and button still work the same way.

## Next steps

- [Create a preview project](../../docs/first-project.md) with the same panel.
- [Open the Rust API reference](../../docs/README.md#api-reference) to see how to test updates without a browser.
- [Add a volume slider](../../crates/forma/guide/model.md).
- [Check the example or export an offline copy](../../docs/preview.md#check-and-export).
