# Skins

The mood widget is the big picture in the middle of eyemon. What it looks like
is a skin: the **eye**, the **fire** and the **bonsai** come built in, `w`
switches between them, and a preset picks one:

```toml
[widget]
skin = "fire"
```

A skin is about two hundred lines of Rust, and this page shows how to write
one.

## What a skin gets

Every frame a skin gets the same `Signals` (`crates/eyemon-core/src/signals.rs`),
whatever metrics the preset picked:

| Signal | What it is | By default |
| --- | --- | --- |
| `load` | 0..1, plus `nervous` while its metric is alert or unusual | CPU |
| `memory` | 0..1 | RAM |
| `flow` | 0..1 of the adaptive network scale | network |
| `jitter` | 0..1; `nervous` is what the eye twitches on | CPU temperature |
| `heat` | 0..1 | GPU temperature |
| `errors` | 0..1: the share of remote targets in trouble, or of local metrics without targets | |
| `level` | `Calm`, `Alert`, `Critical`, `Down`: the worst of everything | |
| `anomaly` | some metric is unusual, even if the level is calm | |
| `critical_for` | how long the level has been critical | |
| `focus` | what the level is about: a metric, or the targets | |
| `music` | `Some(bass, mid, high, kick)` while zen is open | |

The preset decides which metric feeds which signal (`[mapping]`), so a skin
never needs to know about CPUs or networks.

## The trait

```rust
pub trait MoodWidget: Send {
    fn name(&self) -> &'static str;
    fn legend(&self, map: &ResolvedMapping) -> String;
    fn update(&mut self, signals: &Signals, dt: f32);
    fn render(&mut self, buf: &mut Buffer, area: Rect, ctx: &RenderCtx<'_>);
    // Optional: take_notes, follows_cursor, look, spot, save.
}
```

- `update` runs once a frame with the time since the last one. Ease towards
  targets with time, not frames (`skins::ease`), so the skin looks the same at
  8 fps and at 60.
- `render` writes cells into a ratatui `Buffer`: a glyph and a color each.
  Leave a cell alone to keep the background. `ctx` has the theme, the cell
  aspect (about 2: cells are twice as tall as wide), `half_blocks` and the time.
- `legend` is the line under the widget, e.g. `flame CPU · sparks net · smoke errors`.
- `save` is for a skin with a memory, like the bonsai. It is called every time
  the skin is replaced and on exit. `SkinEnv::state_dir` is `None` when nothing
  should be kept (a simulation, the wallpaper).

## Rules that keep eyemon pleasant

- **An alert always wins.** In zen, follow the music only while
  `level < Alert`.
- **Colors come from the theme.** A skin may have its own hues (fire is orange
  in every theme), but alarm and down should use the theme's status colors
  (`Paint::status`), and dim colors should fade into `bg` (`Paint::dim`).
  `Paint::of(theme)` is `None` on the ANSI fallback: then use `theme.status(…)`,
  `theme.muted` and friends as they are.
- **`--calm-motion` means calm.** Less flicker, no idle motion
  (`SkinEnv::calm_motion`).
- **Any size.** From 1×1 to 300×80, nothing may panic. The registry test draws
  every skin into a range of sizes.
- **Cheap.** A whole 200×55 frame has to fit in 4 ms (`tui::tests::frame_budget`).
- **Deterministic.** Take randomness from `skins::Rng` seeded with
  `SkinEnv::seed`, so snapshot tests are stable.

## Adding one

1. Make `crates/eyemon/src/skins/lava.rs` with a struct that implements
   `MoodWidget`. `fire.rs` is a good start: a grid, particles, a few eased signals.
2. Register it in `crates/eyemon/src/skins/mod.rs`:

   ```rust
   mod lava;
   pub const SKINS: &[(&str, MakeSkin)] = &[
       // …
       ("lava", |env| Box::new(lava::Lava::new(env))),
   ];
   ```

3. Add snapshot tests for calm, alert and down (see the end of `fire.rs`), run
   `cargo test`, and look at the new `.snap` files.
4. Try it: `eyemon --simulate storm --skin lava` (the scenarios are `calm`,
   `overheat`, `leak` and `storm`).

## Skins waiting for someone

These are ideas, not code yet: pick one.

| Skin | How it reads the signals |
| --- | --- |
| **Weather** | clear sky when calm, clouds with `load`, rain with `errors`, lightning on a spike (`anomaly`), fog with `jitter` |
| **Sea** | wave height is `load`, a storm on alert, still water in zen; the lighthouse goes dark when `Down` |
| **Aquarium** | fish count is `load`, their speed `flow`, murky water `memory`, bubbles `heat`; a fish floats belly up when `Down` |
| **Mascot** | a pixel creature that sleeps at night, jumps on spikes and gets nervous with `jitter` |
| **Orbits** | one satellite per remote target, speed by its rate, color by its state; a target that goes down leaves its orbit. Fits 6–10 targets where the eye cannot |
| **City at night** | lit windows are `load`, cars on the roads `flow`, flashing lights `errors`; a blackout when `Down` |
| **Anthill** | ants carry requests between nests (targets): the topology and its jams |
| **Lava lamp** | blobs are processes, size by memory, speed by CPU; the calmest of all, and lovely in zen |

Orbits and anthill want one signal per target, which `Signals` does not carry
yet. Extending it is fine: add the field, fill it in `Signals::from_snapshot`,
and keep the existing skins as they are.
