# eyemon

A terminal system monitor with a living ASCII eye. It is meant to stay open on a
second screen: you notice that something is wrong from the corner of your eye
before you read a single number.

![Calm, then the CPU overheats and the eye cries, then zen](assets/demo.gif)

![Calm: everything within thresholds](assets/calm.png)

| Overheating: the eye turns red and looks at the CPU | Full-screen eye (`e`) |
| --- | --- |
| ![CPU at 99 °C, critical](assets/critical.png) | ![The eye on the whole screen](assets/eye-full.png) |

| A remote check is down: the eye closes | Network storm on the Tokyo Night theme |
| --- | --- |
| ![The api check is down](assets/remote-down.png) | ![Network storm on the Tokyo Night theme](assets/theme-tokyo-night.png) |

All screenshots come from `eyemon --simulate`, so the host, the numbers and the
processes are made up.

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
- **Remote machines and services.** Servers with `eyemon-agent` (a small gRPC
  agent over TLS that also tells which process is busiest) or `node_exporter`
  (through an SSH tunnel that eyemon opens itself), and HTTP health checks. Each
  one gets a row with its level; a server that stops answering is `down`, and
  the eye closes.
- **History.** Every metric, of this machine and of every remote one, is kept
  per minute (mean and max) in SQLite for 30 days, with every event. `h` opens
  it in the monitor; `eyemon history --at "yesterday 03:00"` answers what
  happened at night.
- **It looks at you.** On Hyprland the calm eye follows the mouse cursor across
  monitors while it moves, and narrows its pupil when the cursor is right over
  it. An alert still wins: then it looks at the panel in trouble.
- **Zen.** `z` puts the eye to sleep under an aurora that follows whatever the
  system plays: bass opens the eye and widens the pupil, beats send ripples,
  mids light the aurora, highs the stars. A real alert still shows through.
- **Cheap to run.** About 3 % of one core at 30 fps on a 200×55 terminal, and it
  slows the eye down to 8 fps while the machine is busy, or, on Hyprland, while
  another window is fullscreen on any monitor (a game, a video; `fullscreen` in
  the header).

Linux only for now.

## Install

**Arch Linux.** [`contrib/aur/PKGBUILD`](contrib/aur/PKGBUILD) builds
`eyemon-git` (the monitor and its launchers) and `eyemon-agent-git` (the agent
and its systemd unit) from the latest commit:

```sh
git clone https://github.com/SargeraSSS/eyemon && cd eyemon/contrib/aur
makepkg -si
```

**Prebuilt binaries.** Each release has `eyemon` and `eyemon-agent` for x86_64
and aarch64 Linux (glibc 2.35 or newer), with the contrib files and a SHA-256
sum: see [Releases](https://github.com/SargeraSSS/eyemon/releases).

**From source.** Rust 1.89 or newer, and the D-Bus library for notifications
(`dbus` on Arch, `libdbus-1-dev` on Debian and Ubuntu).

```sh
cargo install --git https://github.com/SargeraSSS/eyemon eyemon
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
| `Tab`, `Shift-Tab` | next panel, targets included (terminals narrower than 120 columns) |
| `1`–`9` | switch preset |
| `n` | mute or unmute desktop notifications |
| `h` | history: `←` `→` move, `+` `-` zoom (1 h to 7 days), `End` back to now, `Tab` next machine, `Esc` close |
| `z` | zen: the eye follows the music; `z` or `Esc` leaves |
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

[eye]
follow_cursor = true       # Hyprland: the calm eye looks at the moving cursor

[zen]
audio = true               # listen to the system output while zen is open

[history]
enabled = true             # per-minute history in SQLite
days = 30                  # older data is deleted (about 1 MB a day per machine)
```

### Zen

Zen listens to the monitor of the default output (what you hear, not the
microphone) through `pw-record`, or `parec` without PipeWire. Sound is read only
while zen is open, analysed in memory (a 2048-point FFT, bass/mid/high bands and
beats) and never stored. With `zen.audio = false`, or without either program, the
eye just breathes. Zen costs about 4 % of one core, `pw-record` included.

### History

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

### Remote machines and health checks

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

On the server (Linux, Rust 1.89+):

```sh
cargo install --git https://github.com/SargeraSSS/eyemon eyemon-agent
sudo install -m755 ~/.cargo/bin/eyemon-agent /usr/local/bin/
sudo eyemon-agent init --host vps.example.com   # prints the config for eyemon
```

`init` creates a self-signed certificate, its key and a random token in
`/etc/eyemon-agent`, and prints what to copy to your computer: the certificate
(`scp`) and an `[[agent]]` block with the token. Then run it, either directly:

```sh
sudo eyemon-agent serve   # listens on 0.0.0.0:7300
```

or as a hardened service (throwaway user, read-only system, the key handed over
by systemd), with [`contrib/eyemon-agent.service`](contrib/eyemon-agent.service):

```sh
sudo install -m644 contrib/eyemon-agent.service /etc/systemd/system/
sudo systemctl enable --now eyemon-agent
```

Open port 7300/tcp in the firewall, ideally only for your IP. On your computer:

```toml
[[agent]]
name = "vps"
url = "https://vps.example.com:7300"
token = "…"                                  # printed by init
ca = "~/.config/eyemon/agents/vps.pem"       # the agent's cert.pem
# interval_s = 2
# processes = 5                              # busiest processes to send
```

The certificate is trusted by itself, whatever name or IP you connect to, so
there is no domain or CA to set up. A wrong token, a wrong certificate or an
agent that stops answering shows up as the reason in the targets panel; eyemon
reconnects with a growing pause (1 s to 30 s, with jitter).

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
| history | `~/.local/state/eyemon/history.sqlite` (pruned by `history.days`) |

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

## Live wallpaper

`eyemon --wallpaper` draws only the eye, with no header, panels or keys bar, and
sends no notifications and writes no history (your main eyemon does those).
Add `--zen` and the wallpaper follows the music.

To put it behind your windows on Hyprland, use the
[hyprwinwrap](https://github.com/hyprwm/hyprland-plugins/tree/main/hyprwinwrap)
plugin:

```sh
hyprpm add https://github.com/hyprwm/hyprland-plugins
hyprpm enable hyprwinwrap
```

then point it at eyemon's wallpaper window (hyprlang config):

```ini
plugin {
    hyprwinwrap {
        class = org.eyemon.wallpaper
    }
}
```

and start it with [`contrib/eyemon-wallpaper`](contrib/eyemon-wallpaper)
(`eyemon-wallpaper --zen` for the music), e.g. from your autostart. A
transparent terminal background makes it look best.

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

The GIF at the top is made with `tools/record-gif.py` from a `--simulate` run
(`cargo build --release` first); it needs tmux, ffmpeg and Pillow.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
