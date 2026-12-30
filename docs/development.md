# Developing Forma

[Contributor guide](../CONTRIBUTING.md) · [UI architecture](architecture.md) · [Engine internals](internals.md) · [Crate boundaries](#build-and-runtime-boundaries) · [Development checks](#development-checks)

For plugin development, see [plugin setup and deployment](plugin.md).

## Follow a view through the source

Start at the [public API](../crates/forma/src/lib.rs) or a working [example](../examples/).

### Application and engine

| Stage | Where to start |
| --- | --- |
| Define a program | [Program and surfaces](../crates/engine/runtime/src/lib.rs), [store](../crates/engine/runtime/src/store.rs), [effects](../crates/engine/runtime/src/effects.rs), [mounted state](../crates/engine/runtime/src/session.rs), [input routing](../crates/engine/runtime/src/input.rs), [navigation](../crates/engine/runtime/src/navigation.rs) |
| Trace a field change | [Accessor generation](../crates/engine/runtime-macros/src/lib.rs), [read tracking](../crates/engine/runtime/src/observe.rs), [transactions](../crates/engine/runtime/src/store.rs), [mount subscriptions](../crates/pumpkin/src/state.rs), [tick dispatch](../crates/pumpkin/src/schedule/mod.rs) |
| Place a world hierarchy | [Declarations](../crates/engine/runtime/src/world.rs), [observer batches](../crates/engine/runtime/src/world/mount.rs), [spatial storage](../crates/engine/spatial/src/tree.rs), [ray tests](../crates/engine/spatial/src/picking.rs), [pickup and placement](../crates/engine/runtime/src/world/interaction.rs) |
| Display a model | [Native entities](../crates/pumpkin/src/world/display/models.rs), [GLB importer](../crates/engine/assets/src/models/glb.rs), [WebGL stage](../crates/preview/src/web/client/world.rs) |
| Declare a component | [View resolution](../crates/engine/model/src/view/mod.rs), [tree and binding table](../crates/engine/model/src/view/resolved.rs), [modifiers](../crates/engine/model/src/view/properties.rs), [input and keys](../crates/engine/model/src/view/input.rs), [virtual lists](../crates/engine/model/src/virtual_list/mod.rs) |
| Assemble a themed control | [Components](../crates/widgets/src/lib.rs), [controls](../crates/widgets/src/controls.rs), [collections](../crates/widgets/src/collections.rs), [selections](../crates/widgets/src/selection.rs), [lazy rows](../crates/widgets/src/virtual_list.rs) |
| Customize resolved drawing | [Nodes and variants](../crates/engine/model/src/node/mod.rs), [placement](../crates/engine/model/src/node/layout.rs), [appearance](../crates/engine/model/src/node/appearance.rs), [bindings](../crates/engine/model/src/node/interaction.rs) |
| Record a display list | [Painter](../crates/engine/model/src/painter/mod.rs), [drawing groups](../crates/engine/model/src/painter/group.rs), [image fitting](../crates/engine/model/src/image.rs) |
| Define a vector graphic | [Commands and view box](../crates/engine/model/src/vector/mod.rs), [paths](../crates/engine/model/src/vector/path.rs), [paints](../crates/engine/model/src/vector/paint.rs), [SVG import](../crates/engine/vector/src/svg/mod.rs) |
| Lay out text | [Measurement](../crates/engine/layout/src/rich/mod.rs), [line breaking](../crates/engine/layout/src/rich/lines.rs), [paint and glyph discovery](../crates/engine/layout/src/rich/paint.rs) |
| Measure and project | [Layout algorithms](../crates/engine/layout/src/arrange/), [projection](../crates/engine/layout/src/pass/mod.rs), [anchors and linked views](../crates/engine/layout/src/pass/overlay.rs), [hit regions](../crates/engine/layout/src/pass/hit.rs) |
| Render and update a canvas | [Frame lifecycle](../crates/engine/render/src/canvas/mod.rs), [bindings](../crates/engine/render/src/bindings.rs), [input](../crates/engine/render/src/canvas/input.rs), [scrolling](../crates/engine/render/src/canvas/scroll.rs), [transitions](../crates/engine/render/src/motion/tracks.rs) |

### Pumpkin

| Stage | Where to start |
| --- | --- |
| Connect a plugin | [Client](../crates/pumpkin/src/api/mod.rs), [runtime service](../crates/pumpkin/src/api/service.rs), [program host](../crates/pumpkin/src/program/mod.rs), [shared models](../crates/pumpkin/src/program/shared.rs) |
| Declare a plugin surface | [Page builders](../crates/pumpkin/src/api/spec/page/mod.rs), [content and actions](../crates/pumpkin/src/api/spec/mod.rs), [state subscriptions](../crates/pumpkin/src/state.rs) |
| Start or update a mount | [Mount](../crates/pumpkin/src/api/mount/mod.rs), [lifecycle phases](../crates/pumpkin/src/api/phase.rs), [frame reuse](../crates/pumpkin/src/api/prepare/mod.rs), [background work](../crates/pumpkin/src/api/prepare/worker.rs), [publication](../crates/pumpkin/src/api/mount/render.rs) |
| Route a server tick | [Driver](../crates/pumpkin/src/api/driver.rs), [scheduler](../crates/pumpkin/src/schedule/mod.rs), [subscribers](../crates/pumpkin/src/schedule/subscribers.rs), [page timers](../crates/pumpkin/src/program/timers.rs), [runtime](../crates/pumpkin/src/runtime/mod.rs) |

### Browser preview

| Stage | Where to start |
| --- | --- |
| Register a preview | [Program adapter](../crates/preview/src/workbench/program.rs), [workbench](../crates/preview/src/workbench/mod.rs), [compilation and validation](../crates/preview/src/workbench/build.rs), [dispatch and motion](../crates/preview/src/workbench/runtime.rs) |
| Run a preview session | [Session state](../crates/preview/src/session/mod.rs), [input routing](../crates/preview/src/session/input.rs), [frame publication](../crates/preview/src/session/frame.rs) |
| Inspect preview pixels | [Rasterizer](../crates/preview/src/raster/mod.rs), [glyph stream](../crates/preview/src/raster/stream.rs), [native text](../crates/preview/src/raster/native.rs), [textures](../crates/preview/src/raster/texture.rs), [carrier glyphs](../crates/preview/src/raster/carrier.rs) |
| Serve a preview | [Request protocol](../crates/preview/src/protocol.rs), [HTTP transport](../crates/preview/src/server/http.rs), [session worker](../crates/preview/src/server/render.rs), [request handlers](../crates/preview/src/server/routes.rs) |
| Change the browser workbench | [Leptos components](../crates/preview/src/web/client/workbench.rs), [event loop](../crates/preview/src/web/client/runtime.rs), [live and offline backends](../crates/preview/src/web/client/backend.rs), [document packaging](../crates/preview/src/web/native.rs) |

[Program tests](../crates/forma/tests/program.rs), [composition tests](../crates/forma/tests/composition/) and [widget tests](../crates/forma/tests/widgets.rs) exercise the public API across layers. See [Development checks](#development-checks) to run them.

## Build and runtime boundaries

Keep reusable controls in `forma-widgets` as ordinary view builders. Put shared placement and interaction rules in the model and engine so custom views get the same behavior. Keep packet handling in the Pumpkin adapter and application state in the plugin.

| Layer | Responsibility | Dependencies within Forma |
| --- | --- | --- |
| [Localization](../crates/engine/i18n/) | Compile catalogs and resolve messages for a locale | [Catalog macros](../crates/engine/i18n-macros/) |
| [Motion](../crates/engine/motion/) | Interpolation, easing, springs, timelines and playback | Independent |
| [Spatial](../crates/engine/spatial/) | Hierarchical transforms, placement, transitions and picking | Motion |
| [Model](../crates/engine/model/) | Views, nodes, styles, geometry, input and drawing commands | Localization and motion |
| [Widgets](../crates/widgets/), [projection](../crates/engine/projection/) and [vector](../crates/engine/vector/) | Controls, projected data and vector geometry | Each uses only the model |
| [Layout](../crates/engine/layout/) | Measure content and project nodes into a scene | Model and projection |
| [Assets](../crates/engine/assets/) and [font compiler](../crates/engine/font-compiler/) | Build the glyph atlas, recipes and pack | Model, projection and vector support, with the compiler also using assets |
| [Renderer](../crates/engine/render/) | Prepare frames and route input against their geometry | Motion, layout, projection, model, assets, font compiler and vector |
| [Post effects](../crates/engine/post/) | Declare image operations, validate GLSL and emit pack and preview resources | Model, plus assets for native builds |
| [Runtime](../crates/engine/runtime/) | Register surfaces, track observable fields, select effects and hold model and session state | [Observable derive](../crates/engine/runtime-macros/), spatial, render, model, post effects and localization |
| [Preview](../crates/preview/) | Run programs, inspect frames and serve the workbench | Engine crates |
| [Facade](../crates/forma/) | Application imports through `forma::prelude` and `forma::drawing` | Engine, widgets and optional preview |
| [Tools](../crates/tools/) | CLI, validation, export and packaging | Engine, [native fonts](../crates/native-fonts/) and preview |
| [Pumpkin adapter](../crates/pumpkin/) and [host](../crates/pumpkin-host/) | Manage mounts, deliver resources and send packets | Adapter uses the facade and engine. Host uses the adapter. |

### Feature boundaries

- `forma-post/build` compiles glslang using the native C++ toolchain. Only native builders retain recipe factories. The game adapter selects resource IDs and the browser consumes compiled pass tables.

- `forma-discovery` walks document windows and replays resolved samples against a glyph index. Its `build` feature also merges plugin resources into one atlas. Hosts implement `Scenario` for their snapshot and `pack::Source` for pack registration. Preview supplies observer, language and theme variants.
- Only `forma-preview` depends on Leptos. Native preview tools use its server-side renderer to produce the document once. The WebAssembly module mounts the interactive components in the browser. The default engine, widgets and game adapter have no web dependency.
- Cargo discovers each package under `examples/*`. Keep each example’s source, assets and tests in its own directory. Do not import files from another example or add a shared example module. Examples can use `forma`, `forma-tools` and `forma-pumpkin` independently. No workspace package depends on an example. Root builds select the crates under `crates/` by default. Use `-p` for one example or `--workspace` for all packages.
- [`xtask`](../xtask/Cargo.toml) is a private workspace binary for maintainers. The [Cargo alias](../.cargo/config.toml) runs it on demand. It invokes the example CLIs without linking the examples into the tool. No library or example depends on it.
- The facade enables the `svg` feature of `forma-vector` for `forma::drawing::parse_svg` and `parse_path_data`. Engine crates and preview can rasterize prepared graphics without compiling the parser. Cargo unifies features when building multiple consumers together.

## Development checks

Use the [contributor guide](../CONTRIBUTING.md#find-the-code-and-run-a-test) to choose a focused test for your change. Run the following workspace checks from the repository root with the [workspace toolchain](../rust-toolchain.toml).

| Command | What it checks |
| --- | --- |
| `cargo xtask lint` | Formatting, native and WebAssembly Clippy checks, and the workspace rustdoc build with warnings treated as errors |
| `cargo test --locked --workspace --all-features` | Unit tests, integration tests and rustdoc examples. HTTP tests need permission to listen on the loopback interface. |
| `cargo xtask parity` | Loads resources from each exported HTML file into a native Rust session and tests audio controls, per-player themes, Arabic plural forms and Demo navigation. |
| `cargo xtask dist` | Runs the same checks and [builds all examples](preview.md#build-all-examples) with offline HTML, verified resource packs and the standalone Pumpkin plugin. Append an example name to publish just that example. |

Run `cargo xtask help` to list the [workspace tasks](../xtask/src/main.rs). Run `cargo test -p forma-quickstart --test offline` to test directly using a locally built atlas. Both `parity` and `dist` run each example’s `tests/offline.rs` with the exported HTML. The [workspace task](../xtask/src/examples.rs) validates the WebAssembly module and its exports, then supplies the decoded resource bundle to each example’s own tests. Use the [Quickstart test](../examples/quickstart/tests/offline.rs) as a starting point for a new example.

### CI and release checks

The [CI workflow](../.github/workflows/ci.yml) runs on pull requests, pushes to `main`, and tag pushes. Workspace tests and lint share one runner and its Cargo build directory. Rust 1.98.0 and offline preview checks run in parallel jobs. Jobs restore dependency caches and save them on `main`. A tag push or manual run uses `cargo xtask dist` to check the complete release bundles. The workflow leaves publication to the maintainer.

Before publishing, inspect `git status --short`, run `cargo audit` with an up-to-date RustSec database, and review the [third-party notices](../THIRD_PARTY_NOTICES.md). Build in a clean checkout to keep old artifacts out of the release. The packaging commands remap workspace, home and Cargo cache paths in compiler diagnostics embedded in the outputs. Check binaries and decoded WASM for any remaining local paths, especially when using custom build flags. Verify [plugin installation](../examples/demo/README.md#install-on-pumpkin) against the matching Pumpkin build.

On macOS, `package` sets the install name of each plugin and shared host at link time. Run `otool -D dist/demo/libforma_demo.dylib` to check that the second line reads `@rpath/libforma_demo.dylib`. The install name should contain only `@rpath/` and the filename.

### Locale profiles

The [profile table](../crates/engine/i18n-macros/src/profiles.tsv) contains CLDR-derived formatting data from ICU 78.3. The [catalog compiler](../crates/engine/i18n-macros/src/lib.rs) reads it directly. When updating it, compare the affected locales against the new ICU release, split rows when language settings diverge, and record the new source version here and in the [notices](../THIRD_PARTY_NOTICES.md).

Keep 13 tab-separated fields per row in this order — space-separated locale keys, script, direction, ten digits, grouping separator, decimal separator, minus sign, secondary grouping size, grouping flag for four digits, percent pattern, date pattern, morning time pattern and afternoon time pattern. Preserve nonbreaking spaces and directional marks. Run `cargo test --locked -p forma-i18n -p forma-localization` and inspect the affected examples with the language selector.

### Native fonts

Minecraft Java 26.4 and 26.4.1 produce identical [native font advances](../crates/engine/projection/src/native-26.4.bin). Run `cargo xtask native-fonts vanilla <client.jar> <assets> --check` against either local installation to verify the file. The assets directory must contain `indexes/36.json` and the corresponding objects. Omit `--check` to regenerate it. The two Unicode page directories share identical pages. Each entry stores the regular width and the choice of a half-pixel or whole-pixel bold increment. Missing characters use the client missing-glyph advance.

The [offline importer](../crates/native-fonts/) reads third-party providers and writes a [per-pack configuration](rendering.md#external-native-fonts). The server and WebAssembly player only read the measured data. During distribution, the verifier checks the final ZIP's positioning commands and reference order against the asset index.

Run `cargo xtask unifont path/to/unifont.bdf` with the [GNU Unifont 17.0.04 BMP source](../crates/preview/fonts/OFL.txt) to refresh preview pixels. This operation leaves layout metrics unchanged.

For a focused UI change, run `cargo test --locked -p forma --features preview-build --test program --test composition --test widgets --test themes`. To measure update costs, see [session benchmarks](preview-sessions.md#measure-session-updates).

### Write and test API documentation

Document public items next to their definitions. Start with what the item does. Explain ownership, units and lifecycle constraints where they affect the caller. Link related types and methods with rustdoc links such as ``[`Self::render`]``. Describe when a function returns an error under `# Errors` and when it can panic under `# Panics`.

The [view guide](../crates/forma/README.md) and `forma::guide` share the Markdown chapters in [`crates/forma/guide/`](../crates/forma/guide/). Edit the chapter once. [`src/guide.rs`](../crates/forma/src/guide.rs) includes it with `include_str!` and adds checked links to the Rust API. Keep repository links in the guide index so they work when browsing the source. Give each Rust example its own imports and setup so it can run as a doctest.

Run `cargo test --locked -p forma --features preview-build --doc` while editing a chapter. The `preview-build` feature includes [tests that exercise a real preview session](../crates/forma/guide/testing.md). Omit it for the core view and model examples. To test all workspace examples and rebuild the [local API reference](README.md#api-reference), run these commands.

```sh
cargo test --locked --workspace --all-features --doc
cargo doc --locked --workspace --all-features --no-deps
```

Cargo skips doctests for `forma-host` because it builds only a `cdylib`. Its API still appears in rustdoc. Open `target/doc/forma/index.html` and follow the links to the affected items.


## Spatial development

The [World API](../crates/engine/runtime/src/world.rs) resolves a snapshot for an authorized list of viewers. Each [mount](../crates/engine/runtime/src/world/mount.rs) owns a binding version and retains separate input and transform state for each connection. Supply a monotonically increasing revision covering model, theme, group membership and authorization changes. Reuse a revision only for equivalent inputs. Call `revoke` immediately when a login loses access.

Use `WorldMount::sample_groups` with absolute logical time to advance shared timelines. The callback borrows the group and changed handles. Use `WorldMount::sample` for owned per-viewer lists. A backend retaining a pose baseline can call `WorldInstance::changes_since` with the last installed `sample_revision` for that same ticket. Rebuild when the ticket changes or the result is `None`. Track capture and observer movement separately. For input, look up the mount by its host identity, check the connection and use the binding version delivered with the presentation. The host remains responsible for reach, obstruction and permissions. Use `cancel_capture` on secondary input or when a page takes control.

## Verifying world changes

Start with `cargo test --locked -p forma-runtime --test world --test world_identity` and `cargo test --locked -p forma-preview --features build --test world`. Check the [publication contract](world-architecture.md#publication-contract) and the [benchmark workload](world-architecture.md#verify-the-design).

For a live run, record the build profile, server tick rate, observer count, visible objects, entity pairings and bytes per connection. Separate initial publication from steady motion. Repeat join, leave, revoke, regrant and shutdown. Check that routes, captures and outstanding jobs return to baseline. Record simulated counts separately from measurements on a running server.
