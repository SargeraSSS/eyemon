# eyemon

A terminal system monitor with a living ASCII eye. It is meant to stay open on a
second screen: you notice that something is wrong from the corner of your eye
before you read a single number.

```
 eyemon host · preset balanced · theme solitude                                    ● CRITICAL  11:55:36
╭ cpu ────────────────────────────── 12 threads · 4.1 GHz ╮╭ mood · proto ─────────────── critical ╮
│96%  load 11.97 · 99°C · fans 6410/6510 rpm · up 1h 0m   ││        .:===-:..:::-:::..             │
│                                 ▅▅▄▅▆▆▇▇▆▆▅▄▆▅▆▇▆▆▆▄▅▅││     .-==-:..     @@@@@@@@......@@@@   │
│                                 █████████████████████││  .:-==:..::-::.  @@@@........  ....@@@ │
│C0  ████████████████████··   96%  C1  ████████████  100%││ :-=-:..::::..  @@@.:***+--**=-::::.@@@│
...
│11:55:32  WARN  cpu_temp     99.0°C ≥ 90°C for 20s → alert                                         │
│11:55:35  ERROR cpu_temp     99.0°C ≥ 98°C for 20s → critical                                      │
```

- **The eye shows the worst state.** Calm: slow breathing, idle glances.
  Alert and critical: the iris takes the status color, the eye opens wide,
  twitches when the CPU overheats, cries after ten seconds of critical, and looks
  at the panel that is in trouble.
- **The panels show the numbers:** CPU and cores, GPU (NVIDIA), memory, swap,
  zram, disks, network, processes, and an event log.
- **Two kinds of detection.** Absolute thresholds held for a while
  (`cpu_temp ≥ 90 °C for 20 s`) set the level and send desktop notifications.
  Deviations from your own baseline (an EWMA with a z-score) only go to the event
  log and the eye, never to notifications: a gaming laptop at 100 % CPU is normal.
- **Colors follow the Omarchy theme**, live: switch the theme and the monitor
  recolors within a second. Status colors keep fixed hues (green, amber, red),
  with lightness adjusted for contrast on the current background.
- **Cheap to run.** About 3 % of one core at 30 fps on a 200×55 terminal, and it
  slows the eye down to 8 fps while the machine is busy.

Linux only for now. Remote machines (node_exporter over SSH, a small agent) are
planned after the MVP.

## Install

Rust 1.85 or newer, and the D-Bus library for notifications (`dbus` on Arch,
`libdbus-1-dev` on Debian and Ubuntu).

```sh
cargo install --path crates/eyemon
eyemon
```

### App launcher (Hyprland)

```sh
install -m755 contrib/eyemon-open ~/.local/bin/
sed 's/^Exec=eyemon-open$/Exec=eyemon-open eDP-1/' contrib/eyemon.desktop \
  > ~/.local/share/applications/eyemon.desktop
```

eyemon then shows up in the app launcher. `eyemon-open` opens it in a terminal
window, or focuses the window if eyemon is already open, so it never runs
twice. The optional argument (`eDP-1` above, or `$EYEMON_MONITOR`) is the
monitor the window moves to; leave it out to open on the focused one. It uses
`omarchy-launch-tui` when present and `$TERMINAL` otherwise, and needs `jq`.
Bind it to a key the same way: `eyemon-open eDP-1`.

GPU data comes from NVML, which ships with the NVIDIA driver. Without an NVIDIA
GPU the panel says so and everything else works.

On hybrid laptops eyemon first checks whether the discrete GPU is awake
(`/sys/bus/pci/devices/*/power/runtime_status`) and does not touch NVML while it
sleeps, because asking NVML would wake it up and drain the battery. When the GPU
has no processes, eyemon stops polling for 20 s so it can fall asleep. Set
`gpu.wake_dgpu = true` to poll it anyway.

## Keys

| Key | Action |
| --- | --- |
| `q`, `Ctrl-C` | quit |
| `e` | eye: normal → full screen → hidden |
| `s` | sort processes by CPU or RAM |
| `/` | filter processes; `Enter` keeps the filter, `Esc` clears it |
| `Tab`, `Shift-Tab` | next panel (terminals narrower than 120 columns) |
| `1`–`9` | switch preset |
| `n` | mute or unmute desktop notifications |
| `?` | help: keys, presets and where the files are |

## Configuration

`eyemon paths` shows where everything lives. `eyemon check-config` validates the
config and prints the effective values. All keys are optional.

```toml
# ~/.config/eyemon/config.toml
preset = "balanced"        # preset to start with
theme = "auto"             # auto (Omarchy), ansi, or a path to a colors.toml
sample_interval_ms = 1000  # how often sources are read
history_minutes = 15       # history kept in RAM for the charts
notifications = true       # false starts muted (n still toggles)

[log]
retention_days = 14        # older log files are deleted
max_total_mb = 20          # and the oldest go first above this size
level = "info"             # technical log: error, warn, info, debug, trace

[gpu]
wake_dgpu = false          # poll a sleeping discrete GPU anyway
```

Command line options override the file: `--preset`, `--theme`, `--fps`,
`--no-notify`, `--calm-motion` (no saccades), `--half-blocks` (smoother eye,
truecolor themes only), `--log-level`.

### Files

| What | Where |
| --- | --- |
| config | `~/.config/eyemon/config.toml` |
| your presets | `~/.config/eyemon/presets/*.toml` |
| event journal | `~/.local/state/eyemon/events-YYYY-MM-DD.log` (local date) |
| technical log | `~/.local/state/eyemon/eyemon.YYYY-MM-DD.log` (UTC date) |

Both logs are pruned at startup and once a day by `log.retention_days` and
`log.max_total_mb`. The newest file of each kind is never deleted.

## Presets

A preset is a detection profile: thresholds, how sensitive the baseline is, which
metric drives which part of the eye, the frame rate, notifications. Four are
built in:

| Key | Preset | For |
| --- | --- | --- |
| `1` | `balanced` | the default |
| `2` | `sensitive` | lower thresholds, earlier anomalies, notifications from alert on |
| `3` | `calm` | only big deviations, 20 fps |
| `4` | `gaming` | hot is expected: higher temperature thresholds, eco mode from 60 % CPU |

To make your own, copy [`presets/balanced.toml`](presets/balanced.toml) into
`~/.config/eyemon/presets/`, change `name` and `key`, and edit. A file with the
name of a built-in preset replaces it. Files are reloaded while eyemon runs; a
broken file shows up in the events panel and the previous version stays active.

```toml
name = "mine"
key = 5

[detect]
half_life_s = 120   # how fast the baseline follows the metric
z_enter = 3.2       # deviation (in σ) that counts as unusual
z_exit = 1.5        # and where it ends
hold_s = 10         # how long it must last; shorter bursts are ignored
min_std_frac = 0.03 # σ never goes below this fraction of the metric's scale

[eye]
shader = "proto"
fps_max = 30
fps_eco = 8
eco_cpu_pct = 85    # above this total CPU for 5 s the eye slows down

[notify]
enabled = true
min_level = "critical"  # or "alert"
cooldown_s = 600        # per metric; a worse level still notifies

[[rule]]
metric = "cpu_temp"
warn = 90.0         # alert after hold_s at or above this
crit = 98.0         # critical after hold_s at or above this
hold_s = 20
# clear = 85.5      # alert ends below this (default 0.95 × warn)

[mapping]
pupil = "cpu_total"
pulse = "cpu_total"
redness = "ram_used_pct"
iris_spin = "net_total_mb_s"
twitch = "cpu_temp"     # twitches while this metric is alert or unusual
heat = "gpu_temp"
```

Metrics: `cpu_total`, `cpu_temp`, `ram_used_pct`, `swap_used_pct`,
`swap_rate_mb_s`, `net_rx_mb_s`, `net_tx_mb_s`, `disk_read_mb_s`,
`disk_write_mb_s`, `gpu_util`, `gpu_temp`, `gpu_power_w`, `gpu_vram_used_pct`,
`disk_used_pct` (the fullest disk), `top_proc_rss_pct` (the process using the most
RAM). The mapping also accepts `net_total_mb_s`. Rates in rules are in MB/s.

A level drops back once the value stays below the clear bound for half of
`hold_s`; critical drops to alert below `warn`. Switching presets re-evaluates
all levels under the new thresholds.

## Autostart on the second screen

eyemon is a terminal program; the window manager decides where it goes. This is
for Omarchy (Hyprland 0.56 with the Lua config) with the laptop screen `eDP-1` as
the second screen. Check your output names with `hyprctl monitors`.

`~/.config/hypr/autostart.lua`:

```lua
o.exec_on_start("omarchy-launch-tui --app-id=org.eyemon eyemon")
```

`~/.config/hypr/hyprland.lua` (or any file it loads):

```lua
o.window("org.eyemon", { monitor = "eDP-1" })
```

`omarchy-launch-tui` opens the default terminal with the given app id, which is
what the rule matches. With the older `hyprland.conf` syntax the same is:

```ini
exec-once = uwsm-app -- xdg-terminal-exec --app-id=org.eyemon -e eyemon
windowrule = match:class org.eyemon, monitor eDP-1
```

## Trying it without a crisis

A hidden option replaces the system, sensor and GPU readings with a scenario, so
you can watch every reaction. Simulations are not written to the journal.

```sh
eyemon --simulate overheat   # CPU heats to 99 °C, critical, cries, cools down
eyemon --simulate leak       # RAM fills up to 96 %
eyemon --simulate storm      # network bursts and a hot GPU
eyemon --simulate calm
```

Each scenario loops. Add `--no-notify` to keep your desktop quiet.

## Your own eye

The eye is a shader: a function from a point to a brightness and a tint,
evaluated for every cell, like a fragment shader. Implement `EyeShader` in
[`crates/eyemon/src/eye/`](crates/eyemon/src/eye/):

```rust
use eyemon_core::mood::Mood;
use crate::eye::{EyeShader, FrameGeom, Shade, Tint};

pub struct Dot { open: f32 }

impl EyeShader for Dot {
    fn name(&self) -> &'static str { "dot" }

    // Once per frame: read the mood (pupil, openness, gaze, alarm, …).
    fn begin_frame(&mut self, mood: &Mood, _geom: &FrameGeom) {
        self.open = mood.open_eff;
    }

    // Eye units: x in -1..1, y grows downwards, both axes to the same scale.
    fn shade(&self, x: f32, y: f32) -> Option<Shade> {
        let r = (x * x + y * y).sqrt();
        (r < 0.3 * self.open).then(|| Shade { brightness: 1.0 - r / 0.3, tint: Tint::Accent })
    }
}
```

Register it in `SHADERS` in `eye/mod.rs`, then pick it in a preset with
`[eye] shader = "dot"`. Brightness picks the ASCII character (` .:-=+*#%@`) and,
on truecolor themes, how strongly the tint shows. Tints are theme colors adjusted
to the mood: `Accent` turns amber or red with the level, `Vessel` is the red of
the blood vessels, `Halo` is for glow around the eye.
[`eye/proto.rs`](crates/eyemon/src/eye/proto.rs) is a complete example: lids,
lashes, iris, pupil, glints, vessels and stress waves.

## Development

```sh
cargo test --workspace          # unit, property and snapshot tests
cargo insta review              # after an intended UI change
cargo run -p eyemon-sources --example dump   # one reading from every source
cargo run -p eyemon-core --example theme_dump -- path/to/colors.toml
```

The workspace has three crates: `eyemon-core` (pure logic: detection, mood,
colors, state), `eyemon-sources` (reading the system, one thread per source,
restarted on failure) and `eyemon` (the terminal UI).
