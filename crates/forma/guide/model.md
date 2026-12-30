# From model to action

The Quickstart panel stores a single `bool`. Add a volume slider by keeping `muted` and `volume` together in an `Audio` model. Muting should disable the slider and preserve its last value.

## Follow the data

1. `initial` gives the player an unmuted panel at 50% volume.
2. `view` reads the model. Moving the slider sends `Msg::SetVolume`, and toggling the switch sends `Msg::SetMuted`.
3. `update` changes only the requested field. On the next view, `.enabled(!*audio.muted())` decides whether the slider accepts input. Only `Reset` restores both fields.

## Add the slider

In the Audio panel preview project, replace `src/audio.rs` with the code below and run `cargo run -- preview`. To try the same change in Quickstart, edit `examples/quickstart/src/audio.rs` and run `cargo run -p forma-quickstart -- preview` from the repository root.

```rust
use forma::prelude::*;

/// Settings shown by the Audio panel.
#[derive(Clone, Observable)]
pub struct Audio {
    muted: bool,
    volume: u32,
}

/// Changes requested by the controls.
#[derive(Clone, Copy)]
pub enum Msg {
    /// Enable or disable muting.
    SetMuted(bool),
    /// Set the volume as a percentage.
    SetVolume(u32),
    /// Restore both defaults.
    Reset,
}

fn initial() -> Audio {
    Audio {
        muted: false,
        volume: 50,
    }
}

fn update(audio: &mut Transaction<'_, Audio>, msg: Msg, _: UpdateContext) {
    match msg {
        Msg::SetMuted(value) => { audio.set_muted(value); }
        Msg::SetVolume(value) => { audio.set_volume(value); }
        Msg::Reset => { audio.set_muted(false); audio.set_volume(50); }
    }
}

fn view(audio: Read<'_, Audio>) -> View<'_, Msg> {
    let controls = column([
        text("Audio").title(),
        switch("Mute music", *audio.muted(), Msg::SetMuted).height(32),
        slider(0..=100, *audio.volume(), Msg::SetVolume)
            .width(180)
            .enabled(!*audio.muted()),
        button("Reset").height(38).on_press(Msg::Reset),
    ])
    .gap(16);

    stack([card(controls).padding(20).width(320)])
        .align(Align::Center)
        .justify(Align::Center)
}

/// Register the Audio panel with its initial settings.
pub fn program() -> Program<Audio, Msg> {
    Program::new(initial, update).screen("audio", view)
}
```

## Check the result

Try it at [127.0.0.1:4173](http://127.0.0.1:4173).

| Action | Message | What the next view shows |
| --- | --- | --- |
| Drag to 75% | `Msg::SetVolume(75)` | The slider fills 75% of the track. |
| Turn on **Mute music** | `Msg::SetMuted(true)` | The slider stays at 75% and becomes disabled. |
| Click **Reset** in the card | `Msg::Reset` | The switch turns off and the slider returns to 50%. |

`Program::new(initial, update)` stores the model factory and the update function. `.screen("audio", view)` registers a named surface. The return type `View<'_, Msg>` lets the declaration borrow from `Audio` and emit `Msg` values.

## Choose the update granularity

The derived getters borrow fields. A surface subscribes to the fields it reads during composition, including reads in conditional branches. A setter compares only its field. The first effective staged field change clones the model once. Put large immutable data in an `Arc`. The generated `Audio::VOLUME` descriptor also works in generic code as `state.field(Audio::VOLUME)` and `tx.set_field(Audio::VOLUME, value)`.

A score HUD can read only `score()` while a timer reads only `seconds()`. To use public accessors in a different module, import the generated traits alongside the model. Pumpkin tracks these reads automatically. The example shows how a custom host can check whether a clock update affects the HUD.

```rust
use forma::prelude::*;
use forma::runtime::Tracker;

mod game {
    #[derive(Clone, Default, forma::prelude::Observable)]
    pub struct Game {
        pub score: u32,
        pub seconds: u32,
    }
}
use game::{Game, GameRead, GameWrite};

let app: Program<Game, u32> = Program::new(Game::default, |tx, seconds, _| {
    tx.set_seconds(seconds);
})
.hud("score", HudPlacement::default(), |game| {
    text(game.score().to_string()).font(Font::baked_charset("0123456789"))
});
let mut store = app.store();
let revision = store.revision();
let tracker = Tracker::default();
let hud = app.surface("score").unwrap();
let _ = hud.resolve(tracker.read(store.model()), app.appearance(), &Session::default()).unwrap();
let fields = tracker.finish();

let _ = store.update(&app, 12).unwrap();
assert!(store.unchanged_since(revision, &fields));
let _ = store.update(&app, 12).unwrap();
assert_eq!(store.revision(), 1);
```

Finish tracking after resolving the view, including its deferred children. Compare revisions from the same store history. After skipping a single unrelated update, remember the new revision. A gap of two or more updates requires another read.

| Operation | When the host sees a change |
| --- | --- |
| `tx.set_score(n)` or `tx.set_field(Game::SCORE, n)` | When the field differs. A generic setter requires `T: PartialEq` only when called. |
| `tx.replace_field(Game::SCORE, n)` or `tx.edit_field(Game::SCORE, f)` | Always marks the field, even if the value stays equal. Use `#[observable(replace)]` to generate `replace_score(n)` for fields without cheap equality. |
| `tx.set(value)` | When the whole model differs. No model clone is needed to move in a replacement. |
| `tx.replace(value)` or `tx.edit(f)` | Always marks the entire model. |

A comparing setter returns whether that call changed the working value. Mounted transactions discard comparing writes that restore the original values. Field setters alone compare only the fields you write. If you call `tx.set(next)` and then change a field, the transaction can compare the final model with the original once more. An explicit edit or replacement still requests a refresh even if a later setter restores the value. Commands still run after validation. Direct `Store::update` mutates in place and keeps no original copy for this check.

In a view, `game.score` goes through dereferencing and observes the entire model, as does `game.model()`. Use `game.score()` to observe just that field. A binding that captures a value should read it during composition. Keep mutable application data in transactions so the host can track updates.

Observation follows the top-level fields of the derived struct. Reading one player’s entry from `game.players()` subscribes to the whole `players` field. If each player edits independent settings, consider a separate store per login. A view that reads no fields can still refresh for a local input, language change or animation.

## Store a single value

A scalar such as the Quickstart boolean works directly with `tx.read()` and `tx.set(value)`. To give an indivisible value an explicit wrapper, use `Atom<T>`. Its getter borrows the current value in both declarations and transactions. A view can borrow text from `Read<'_, Atom<String>>` with `state.get().as_str()` for the lifetime of the snapshot.

```rust
use forma::prelude::*;

let app: Program<Atom<u32>, u32> = Program::new(
    || Atom(0),
    |tx, n, _| { tx.set(Atom(n)); },
);
let mut store = app.store();
let _ = store.update(&app, 3).unwrap();
assert_eq!(*store.model().get(), 3);
```
