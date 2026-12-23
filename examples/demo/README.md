# Forma Demo Plugin

The demo runs in the browser and as a Pumpkin plugin. The workbench lists 31 pages, a world panel and a score HUD. The music player shows a now-playing strip during playback.

Use the globe on the dashboard to follow the Minecraft client language or choose English or Simplified Chinese. The preview simulates two independent logins. The world board shares scores while displaying each viewer's language.

## Install on Pumpkin

Use the [required Pumpkin build](../../docs/plugin.md#build-requirements). With Rust installed, run this from the repository root or `examples/demo/`.

```sh
cargo xtask dist demo
```

Open **`dist/demo/` at the repository root**. The two installation files are built together.

| File | Install on |
| --- | --- |
| `libforma_demo.so` (Linux), `libforma_demo.dylib` (macOS) or `forma_demo.dll` (Windows) | Stop Pumpkin, then copy the library into the server's `plugins/` directory. |
| `forma.zip` | Copy the ZIP into the client's `resourcepacks/` directory and enable it in Minecraft. Leave it zipped. |

Start Pumpkin and join the server. Run `/forma` to open the dashboard or use any page command directly. In local mode, opening the Demo assumes you have enabled the ZIP. Minecraft does not report locally enabled packs to the server. For automatic downloads, set `FORMA_PACK_URL` to a direct URL serving that same ZIP before starting Pumpkin. Run `/forma` and accept the download. See [resource pack delivery](../../docs/plugin.md#deliver-the-resource-pack).

The interactive browser preview (`index.html`) in the same directory can stay on your development machine.

## Preview the demo in a browser

Run this in `examples/demo/`.

```sh
cargo run -- preview
```

From the repository root, run `cargo run -p forma-demo -- preview`.

Open [http://127.0.0.1:4173](http://127.0.0.1:4173). **Home** is a dashboard. Click anywhere on a card to open it, or use **WASD** and **Space**. **Back** returns to the dashboard.

| Card | Try it |
| --- | --- |
| World map | Pan across Sky Islands with **WASD** and place two pins to measure the distance in blocks. |
| Skill tree | Unlock Pathfinder at Ember Peaks. Follow the highlighted branches, then return to see your progress. **Reset** clears the skills you unlocked in this session. |
| Market | Scroll through Sunlit Harbor’s stalls, select an item and inspect its inventory slot. Right-click the slot to change the item language. |
| Snake | Steer towards the fruit, pause and restart the game. |
| Icon editor | Draw a 16 × 16 icon. The editor keeps your work when you return to the dashboard. |
| Match control | Change the scores. The dashboard shows the current score for your personal match. |

**Components** groups examples by UI feature. **Experiences** opens all nine interactive examples directly. The globe switches the interface language. The gear opens **Preferences** for the palette, high contrast and reduced motion. Reduced motion skips the entrance animation and stops the glints.

Two controls in the top bar open additional menus.

- **World panel settings** (layers icon) opens a private board configuration with a top-down diagram. Adjust width, distance and angle, then switch on **Place in world**. **Move here** anchors the board in front of you in the current dimension. **Visible to everyone** allows other players to see it. **Let viewers interact** separately enables panel input. Making it private resets that permission. **Score HUD** pins the shared score for you. **Edit shared score** updates the board and everyone’s pinned score. The browser simulates the settings. Use **Matchday panel**, **Matchday showroom** and **Score HUD** in **Views** to inspect the shared score.
- **Music** (note icon) opens a three-track playlist. Choose a title or press **Play** to start. Try **Pause**, **Resume**, the previous and next buttons, and **Stop**. Click the waveform to seek, or select it with the keyboard and press **Space** to advance eight beats. Adjusting the volume changes subsequent notes without restarting the track. Leaving the player keeps the track running. The bottom-left strip disappears when you pause, stop or reach the end of the track.

The strip uses a playback clock independent of the notes. With a stable server clock the resource pack interpolates between updates, normally two per second. The host samples the same clock when interpolation is unavailable.

The browser uses Web Audio to synthesize the notes. Minecraft plays the same melodies and bass lines with [note block sounds](https://minecraft.wiki/w/Note_Block) for the listener alone. The two players use different timbres. In Minecraft, close the menu to see the strip over the world. Other screens hide HUD layers during use.

Search for a page in **Views**, then use [the inspector](../../docs/preview.md#inspect-a-frame) to see its bounds, hit regions and rendering cost.

The demo adds a [Noto Sans CJK SC subset](fonts/OFL.txt) to Forma’s built-in Inter. The subset covers the bundled Chinese labels. Previewing it requires no Pumpkin build. The `package` command enables the plugin automatically.

## Validate and export

For a faster build during development, run one command in `examples/demo/`. Output paths below are relative to the repository root.

| Command | Result |
| --- | --- |
| `cargo run -- package` | Rebuild the standalone plugin and `forma.zip` in `dist/demo/`. |
| `cargo run -- package --shared` | Build a separate host, plugin and ZIP in `dist/demo/shared/`. Install both libraries from that directory together. |
| `cargo run -- export-html` | Update `dist/demo/index.html` for an [offline preview](../../docs/preview.md#offline-html). |
| `cargo run -- check` | Validate sample views and drawing budgets. |
| `cargo run -- pack` | Build only `dist/demo/forma.zip`. If the installed files would disagree, use `package` to rebuild the pair. |

See [output options](../../docs/preview.md#output-locations) for custom directories and file-based runtime indexes.

## Play in Minecraft

The `forma-demo:open` and `forma-demo:score.edit` permissions are granted by default. Deny `forma-demo:score.edit` for spectators to keep the shared match read-only. This permission is checked on every score change, including changes from a menu opened through a board. The personal dashboard simulation remains independent.

| Command | Effect |
| --- | --- |
| `/forma` | Open **Home**. |
| `/forma demo` | Open **Components**. |
| `/forma demo <key>` | Open a demo page from the list below. |
| `/forma demo panel-settings` | Open placement and access controls, pin the score HUD or manage the shared match. |
| `/forma demo match` | View the shared score or edit it from 0 to 99 with permission. This leaves HUD visibility and music playback unchanged. |
| `/forma demo music` | Open the music player. Playback starts when you choose a track or press Play. |
| `/forma showroom` | Place two keyed scoreboards, a stone plinth and a spinning diamond together. Select either board or the diamond to open the live score. This replaces your previous board. |
| `/forma demo clear` | Stop playback and remove your board and personal HUD layers. The shared score stays in place. |

### Demo page keys

| Group | Keys |
| --- | --- |
| Overview | `home`, `lab`, `experiences`, `panel-settings`, `music`, `match` |
| Layout | `flex`, `grid`, `position` |
| Controls | `buttons`, `selection`, `guild-form` |
| Data | `progress`, `collection`, `scroll`, `market` |
| Layers | `overlap`, `popover`, `modal` |
| Appearance | `typography`, `materials`, `themes`, `tempo` |
| Drawing | `icon-editor`, `activity`, `motion`, `chart`, `vectors` |
| Interaction | `map`, `skills`, `snake` |

### In-game controls

- **Screens** require you to dismount and use your own camera. Move the mouse and left-click, or use **WASD** and **Space**. Tap **Shift** to exit. To drag, hold **Shift + Space**, move the pointer, then release **Space**. The games and editors can bind **WASD** directly. In `icon-editor`, the pencil and eraser draw a continuous stroke under the crosshair. **Undo** removes the whole stroke. Focus the grid and press **Space** to enter keyboard drawing. Move past an edge to exit.
- **Matchday panel** controls can be clicked from the front within entity interaction range, typically 3 blocks in Survival or 5 in Creative. Aim at **View match** until the focus corners and pointing hand appear, then click either mouse button. Scroll over the statistics below the scores to see more rows. Each player has their own scroll position. Boards disappear on disconnect and stay out of the world save.
- **Market and inventory** displays vanilla items and a player avatar. Scroll with the wheel or **WASD**. Hover a slot for its name, click to update the bilingual summary, and right-click to switch languages.
- **Native dialogs and forms** use the Minecraft cursor. Close `collection` and `typography` with **Esc**. Close the live `tempo` dialog with its **Exit** control. The `guild-form` guild form has a name field of up to 24 UTF-16 units, a recruitment toggle, a level slider, and a region selector.

## Source layout

The [match controls](src/matchday/mod.rs) use the same score model for a screen, a world panel and a HUD. The menu opens a personal simulation. Use `/forma demo match` on Pumpkin to update the shared score.

The [dashboard](src/demo/pages/home.rs) leaves the Minecraft world visible around and between cards. The browser workbench supplies the neutral background shown in the [dashboard image](../../docs/screenshots/demo.png). The [pack builder](src/art/illustrations.rs) prepares transparent illustrations and reusable map tiles. Only the labels move on entry. The map glints use client-side material effects, so they require no server timer.

| Path | Purpose |
| --- | --- |
| [`src/main.rs`](src/main.rs) | Preview, export and packaging commands |
| [`src/lib.rs`](src/lib.rs) | Entry points for pack compilation, preview, and the Pumpkin plugin |
| [`art/`](art/) | Transparent destination and thumbnail sheets, map and art direction |
| [`src/art/`](src/art/) | Artwork preparation, vector icons, HUD drawing helpers and surface materials |
| [`src/demo/`](src/demo/) | DemoPage catalog, state, themes, and simulations |
| [`src/matchday/`](src/matchday/) | Score model, world board, match controls and score HUD |
| [`src/music.rs`](src/music.rs) | Original arrangements, playback state, beat timing and now-playing strip |
| [`src/pack.rs`](src/pack.rs) | Atlas compilation and budget validation |
| [`src/preview.rs`](src/preview.rs) | Browser preview app and WASM binding |
| [`src/plugin/`](src/plugin/) | Pumpkin lifecycle, player sessions, and command registration |

For shader checks, see [vector calibration](../../docs/rendering.md#vector-calibration).
