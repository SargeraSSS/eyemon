# eyemon

A terminal system monitor with a living ASCII eye. It is meant to stay open on a
second screen: you notice that something is wrong from the corner of your eye
before you read a single number.

![Calm, then the CPU overheats and the eye cries, then zen](assets/demo.gif)

| Overheating: the eye turns red and looks at the CPU | A remote check is down: the eye closes |
| --- | --- |
| ![CPU at 99 °C, critical](assets/critical.png) | ![The api check is down](assets/remote-down.png) |

| Full-screen eye (`e`) | Network storm on the Tokyo Night theme |
| --- | --- |
| ![The eye on the whole screen](assets/eye-full.png) | ![Network storm on the Tokyo Night theme](assets/theme-tokyo-night.png) |

The skins through a storm (`w`): the eye, the fire calm, in alert and out when
the api goes down, the bonsai dropping its leaves.

![The eye, the fire and the bonsai through a network storm](assets/skins.gif)

Everything shown comes from `eyemon --simulate`: the host, the numbers and the
processes are made up.

## Install

On Linux (made for Omarchy and Arch, works on any glibc distribution):

```sh
curl -fsSL https://raw.githubusercontent.com/SargeraSSS/eyemon/main/install.sh | bash
```

This puts `eyemon`, its launchers `eyemon-open` and `eyemon-wallpaper` in
`~/.local/bin` and adds eyemon to the app launcher, with no sudo. It downloads
the latest [release](https://github.com/SargeraSSS/eyemon/releases) for x86_64
or aarch64 and checks its SHA-256; where there is no release, or the binary does
not run (glibc older than 2.35), it builds from source instead (Rust 1.89+,
`git`, and the D-Bus library: `dbus` on Arch, `libdbus-1-dev` on Debian).
At the end it prints a key binding and an autostart line for Hyprland.

- **Update:** run the same command again.
- **Remove:** `... | bash -s -- --uninstall`. Your config and history stay.
- **Your config on another machine:**
  `scp OLD-HOST:.config/eyemon/config.toml ~/.config/eyemon/` (it may hold agent
  tokens, so copy it only to your own machines).
- **A server to watch:** `... | bash -s -- --agent`, see [eyemon-agent](#eyemon-agent).

Other ways: [`contrib/aur/PKGBUILD`](contrib/aur/PKGBUILD) builds `eyemon-git`
and `eyemon-agent-git` (`cd contrib/aur && makepkg -si`), or
`cargo install --git https://github.com/SargeraSSS/eyemon eyemon`.

## What it does

- **The eye shows the worst state.** Calm: slow breathing, idle glances.
  Alert and critical: the iris takes the status color, the eye opens wide,
  twitches when the CPU overheats, cries after ten seconds of critical, and looks
  at the panel that is in trouble.
- **The panels show the numbers:** CPU and cores, GPU (NVIDIA), memory, swap,
  zram, disks, network, processes, remote machines and an event log.
- **Two kinds of detection.** Absolute thresholds held for a while
  (`cpu_temp ≥ 90 °C for 20 s`) set the level and send desktop notifications.
  Deviations from your own baseline (an EWMA with a z-score) only go to the event
  log and the eye, never to notifications: a gaming laptop at 100 % CPU is normal.
- **Remote machines and services.** Servers with `eyemon-agent` (gRPC over TLS,
  with their busiest processes) or `node_exporter` (through an SSH tunnel that
  eyemon opens itself), and HTTP health checks. A server that stops answering is
  `down`, and the eye closes.
- **History.** Every metric of every machine, per minute, for 30 days, with
  every event: `h` in the monitor, or `eyemon history --at "yesterday 03:00"`.
- **Skins.** The eye is one way to draw the mood. `w` switches to a **fire**
  (flames rise with the CPU, sparks with the network, smoke with errors; it goes
  out when a service is down) or a **bonsai** that lives as long as your
  machines do: it grows while things are calm, drops yellow leaves on errors,
  wilts when memory runs out and blossoms after a recovery. The preset picks the
  skin; anyone can [write another](SKINS.md).
- **It looks at you.** On Hyprland the calm eye follows the mouse cursor across
  monitors while it moves, and narrows its pupil when the cursor is over it.
- **Zen.** `z` puts the eye to sleep under an aurora that follows whatever the
  system plays: bass opens the eye, beats send ripples, highs light the stars.
- **Live wallpaper.** `--wallpaper` draws only the eye, to keep behind your
  windows.
- **Colors follow the Omarchy theme**, live. Status colors keep fixed hues
  (green, amber, red) with lightness adjusted for contrast.
- **Cheap to run.** About 3 % of one core at 30 fps on a 200×55 terminal. The
  eye slows down to 8 fps while the machine is busy or another window is
  fullscreen (a game, a video).

An alert always wins: whatever the cursor, the music or the mode, the eye then
shows the state of your machines.

## Keys

| Key | Action |
| --- | --- |
| `q`, `Ctrl-C` | quit |
| `e` | view: the widget normal → full screen → hidden |
| `w` | next skin: eye → fire → bonsai (until the next preset) |
| `s` | sort processes by CPU or RAM |
| `/` | filter processes; `Enter` keeps the filter, `Esc` clears it |
| `Tab`, `Shift-Tab` | next panel, targets included (terminals narrower than 120 columns) |
| `1`–`9` | switch preset |
| `n` | mute or unmute desktop notifications |
| `h` | history: `←` `→` move, `+` `-` zoom (1 h to 7 days), `End` back to now, `Tab` next machine, `Esc` close |
| `z` | zen: the widget follows the music; `z` or `Esc` leaves |
| `?` | help: keys, presets and where the files are |

## Running it

`eyemon` runs in any terminal. `eyemon-open [MONITOR]` (what the app launcher
uses) opens it in a terminal window, or focuses that window if eyemon is
already open, and moves it to `MONITOR` (`hyprctl monitors` lists the names).

On Omarchy, a key in `~/.config/hypr/bindings.lua` and a start on the second
screen in `~/.config/hypr/autostart.lua`:

```lua
o.bind("SUPER + SHIFT + M", "eyemon", "eyemon-open")
o.exec_on_start("eyemon-open eDP-1")
```

With the older `hyprland.conf` syntax:

```ini
bindd = SUPER SHIFT, M, eyemon, exec, eyemon-open
exec-once = eyemon-open eDP-1
```

Command line options override the config: `--preset`, `--theme`, `--fps`,
`--no-notify`, `--calm-motion` (no saccades, a gentler gaze), `--half-blocks`
(a smoother eye, truecolor themes only), `--zen` (start in zen), `--wallpaper`,
`--skin eye|fire|bonsai` (whatever the preset says), `--log-level`.
`eyemon paths` shows where everything lives; `eyemon --reset-bonsai` plants a
new bonsai.

GPU data comes from NVML, which ships with the NVIDIA driver; without an NVIDIA
GPU the panel says so. On hybrid laptops eyemon does not touch NVML while the
discrete GPU sleeps (asking would wake it and drain the battery), and stops
polling for 20 s when the GPU has no processes so it can fall asleep. Set
`gpu.wake_dgpu = true` to poll it anyway.

## Configuration

`eyemon check-config` validates the config and prints the effective values. All
keys are optional.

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

[eye]
follow_cursor = true       # Hyprland: the calm eye looks at the moving cursor

[zen]
audio = true               # listen to the system output while zen is open

[history]
enabled = true             # per-minute history in SQLite
days = 30                  # older data is deleted (about 1 MB a day per machine)
```

### Files

| What | Where |
| --- | --- |
| config | `~/.config/eyemon/config.toml` |
| your presets | `~/.config/eyemon/presets/*.toml` |
| event journal | `~/.local/state/eyemon/events-YYYY-MM-DD.log` (local date) |
| technical log | `~/.local/state/eyemon/eyemon.YYYY-MM-DD.log` (UTC date) |
| history | `~/.local/state/eyemon/history.sqlite` (pruned by `history.days`) |
| bonsai | `~/.local/state/eyemon/bonsai.toml` (its seed, age and leaves) |

Both logs are pruned at startup and once a day by `log.retention_days` and
`log.max_total_mb`. The newest file of each kind is never deleted.

## Presets

A preset is a detection profile: thresholds, how sensitive the baseline is, the
skin, which metric drives which signal, the frame rate, notifications. Four are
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

[widget]
skin = "eye"        # eye, fire or bonsai
fps_max = 30
fps_eco = 8
eco_cpu_pct = 85    # above this total CPU for 5 s the widget slows down
half_blocks = false

[eye]
shader = "proto"    # how the eye skin draws the eye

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

# Signals every skin reads. The eye: load = pupil and pulse, memory = red
# vessels, flow = iris spin, jitter = twitching. The fire: load = flames,
# flow = sparks. The bonsai: memory = wilting.
[mapping]
load = "cpu_total"
memory = "ram_used_pct"
flow = "net_total_mb_s"
jitter = "cpu_temp"     # nervous while this metric is alert or unusual
heat = "gpu_temp"       # a warmer color
```

Older presets keep working: `[eye]` may still hold the frame settings
(`[widget]` wins), and the mapping still accepts `pupil`, `redness`, `iris_spin`
and `twitch`. `pulse` is gone (the pulse follows `load`); a preset whose pulse
followed another metric gets a note in the events panel.

Metrics: `cpu_total`, `cpu_temp`, `ram_used_pct`, `swap_used_pct`,
`swap_rate_mb_s`, `net_rx_mb_s`, `net_tx_mb_s`, `disk_read_mb_s`,
`disk_write_mb_s`, `gpu_util`, `gpu_temp`, `gpu_power_w`, `gpu_vram_used_pct`,
`disk_used_pct` (the fullest disk), `top_proc_rss_pct` (the process using the most
RAM). The mapping also accepts `net_total_mb_s`. Rates in rules are in MB/s.

A level drops back once the value stays below the clear bound for half of
`hold_s`; critical drops to alert below `warn`. Switching presets re-evaluates
all levels under the new thresholds.

## Remote machines

```toml
# A server with node_exporter listening on 127.0.0.1:9100 (no public port).
# eyemon runs `ssh -N -L <free local port>:127.0.0.1:9100 vps` and scrapes
# through it; your keys and ~/.ssh/config are used as they are.
[[host]]
name = "vps"
ssh = "vps"                # a Host from ~/.ssh/config, or user@host
# remote_port = 9100
# interval_s = 5

# Or scrape directly, e.g. on a LAN:
[[host]]
name = "nas"
url = "http://10.0.0.5:9100/metrics"

# An HTTP endpoint: 2xx and 3xx are fine.
[[check]]
name = "api"
url = "https://example.com/health"
# interval_s = 30
# timeout_s = 5
# slow_ms = 1000           # slower answers are an alert
```

On the server, bind `node_exporter` to localhost so it is reachable only through
the tunnel: `node_exporter --web.listen-address=127.0.0.1:9100`.

How the levels work:

- A host uses the thresholds of the active preset (CPU, RAM, swap, disk,
  network, disk IO, temperature if it has sensors), just like this machine.
  Its events and notifications are prefixed with its name (`vps/disk_used_pct`).
- A host or a check is `down` after three failures in a row: no SSH, a refused
  connection, a timeout, an HTTP error. The reason is shown as it came, for
  example `ssh: Permission denied (publickey).`
- A check is an alert when it answers slower than `slow_ms`, or when at least
  20 % of its last 20 requests failed.
- The eye shows the worst of everything and looks at the targets panel when a
  remote target is the problem. A target going down sends a notification.

SSH runs with `BatchMode=yes`, so it never asks for a password inside the
terminal: use a key (and `ssh-agent` if the key has a passphrase).

### eyemon-agent

A small agent that measures a server with eyemon's own code and streams the
numbers over gRPC: no tunnel, TLS with its own certificate, a token, and the
busiest processes too. It measures only while eyemon is connected; with eyemon
watching it takes about 1 % of a core and 10 MB of RAM.

On the server:

```sh
curl -fsSL https://raw.githubusercontent.com/SargeraSSS/eyemon/main/install.sh | bash -s -- --agent --host vps.example.com
```

This installs `/usr/local/bin/eyemon-agent` (sudo), creates a self-signed
certificate, its key and a random token in `/etc/eyemon-agent`, and starts a
hardened systemd service on port 7300 (a throwaway user, a read-only system, the
key handed over by systemd: [`contrib/eyemon-agent.service`](contrib/eyemon-agent.service)).
`--host` is the name or IP eyemon will use. Running it again updates the agent
and keeps the certificate and token; `--agent --uninstall` removes it and keeps
`/etc/eyemon-agent`.

It prints what to copy to your computer: the certificate (an `scp` command) and
an `[[agent]]` block with the token:

```toml
[[agent]]
name = "vps"
url = "https://vps.example.com:7300"
token = "…"                                  # printed by the installer
ca = "~/.config/eyemon/agents/vps.pem"       # the agent's cert.pem
# interval_s = 2
# processes = 5                              # busiest processes to send
```

Open port 7300/tcp in the firewall, ideally only for your IP. The certificate is
trusted by itself, whatever name or IP you connect to, so there is no domain or
CA to set up. A wrong token, a wrong certificate or an agent that stops
answering shows up as the reason in the targets panel; eyemon reconnects with a
growing pause (1 s to 30 s, with jitter).

Without the installer: `eyemon-agent init` and `eyemon-agent serve --help`.

## History

```sh
eyemon history                              # the last hour
eyemon history --at 03:00 --span 2h         # 02:00–04:00 (today, or yesterday if 03:00 is still ahead)
eyemon history --at "yesterday 03:00"
eyemon history --at "2026-12-11 14:30" --span 30m
eyemon history --at -6h
```

For every machine it prints min, mean and max of each metric with a small chart,
then the events of that window. Only time while eyemon was running is recorded:
gaps stay blank. `--simulate` never writes to the history.

## Zen

Zen listens to the monitor of the default output (what you hear, not the
microphone) through `pw-record`, or `parec` without PipeWire. Sound is read only
while zen is open, analysed in memory (a 2048-point FFT, bass/mid/high bands and
beats) and never stored. With `zen.audio = false`, or without either program, the
eye just breathes. Zen costs about 4 % of one core, `pw-record` included.

## Live wallpaper

`eyemon --wallpaper` draws only the eye, with no header, panels or keys bar, and
sends no notifications and writes no history or journal (your main eyemon does
those). Add `--zen` and the wallpaper follows the music; the eye follows the
cursor here too.

To keep it behind your windows on Hyprland, use the
[hyprwinwrap](https://github.com/hyprwm/hyprland-plugins/tree/main/hyprwinwrap)
plugin (`hyprpm add https://github.com/hyprwm/hyprland-plugins`, then
`hyprpm enable hyprwinwrap`) with the class `org.eyemon.wallpaper`, in the
hyprlang syntax:

```ini
plugin {
    hyprwinwrap {
        class = org.eyemon.wallpaper
    }
}
```

and start it with `eyemon-wallpaper` (`eyemon-wallpaper --zen` for the music),
for example from your autostart. A transparent terminal background looks best.

## Trying it without a crisis

A hidden option replaces the system, sensor and GPU readings with a scenario, so
you can watch every reaction. Simulations are not written to the journal.

```sh
eyemon --simulate overheat   # CPU heats to 99 °C, critical, cries, cools down
eyemon --simulate leak       # RAM fills up to 96 %
eyemon --simulate storm      # network bursts and a hot GPU
eyemon --simulate calm
```

The host is called `demo`, the process list and the two remote targets
(`web-1` and `api`) are made up, and nothing connects anywhere, so a recording
shows nothing of your machine. In the storm the `api` check gets slow and then
goes down for half a minute.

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

The workspace has five crates: `eyemon-core` (pure logic: detection, mood,
colors, state), `eyemon-sources` (reading the system, one thread per source,
restarted on failure; remote targets; audio), `eyemon-proto` (the agent's gRPC
protocol), `eyemon-agent` (the agent) and `eyemon` (the terminal UI).

Releases are built by GitHub Actions for every `v*` tag. The GIF at the top is
made with `tools/record-gif.py` from a `--simulate` run (`cargo build --release`
first); it needs tmux, ffmpeg and Pillow.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
