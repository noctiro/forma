# Post effects

Run `cargo run -p forma-post-effects -- preview` and open [the workbench](http://127.0.0.1:4173). Select **Depth test** under **Backdrop**. Toggle **Frosted panel** to see the rounded mask. **Depth of field** keeps the nearest hills sharp. Turn on **Motion trails**, pause and step to inspect the previous frame. **Reverse order** changes which image feeds each effect. Reduced motion disables the trail. Use the player selector or Reconnect to check that history stays local to a connection.

[Screen selection](src/lib.rs) runs per viewer. [Resource declarations](src/resources.rs) compile once for Minecraft and WebGL2. The [post effects guide](../../docs/post-effects.md) explains how to add passes and bindings.

Run `cargo xtask dist post-effects` to build the offline preview and resource pack. For a complete Pumpkin plugin, see [Liquid Glass](../design/README.md#liquid-glass).
