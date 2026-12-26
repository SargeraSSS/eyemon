# eyemon

An eye in your bar that watches over the machine. In one second you see whether
all is well, in five you know why.

![The overview: the eye in the middle, the numbers around it](assets/overview.png)

| It looks around, startles and heats up | The logo of your distribution, in 3D and in characters |
| --- | --- |
| ![The eye](assets/eye.gif) | ![The Arch logo turning in the air](assets/distro.gif) |

| The card in the bar | Calm: four numbers and one sentence |
| --- | --- |
| ![The card](assets/card.png) | ![Calm](assets/calm.png) |

The host, the numbers and the apps in these pictures are made up.

## What it does

- **An eye that is an instrument.** Four rings of light in the iris are the CPU,
  the GPU, the memory and the network, from the outside in. The fibres glow when
  something overheats, the eye looks at the trouble, and it closes when a service
  is down. When all is calm it follows your cursor.
- **One sentence** says what is going on and who is behind it: "CPU at 92 °C.
  Baldur's Gate 3 keeps 6.4 cores busy".
- **Apps, not processes.** A browser is one row, a game goes by its title, and
  everything else is one quiet line. The cross closes an app: the first click
  asks, the second closes, and an app that stays can be forced.
- **One design for every size**, from a card in the bar to a whole monitor.
- **The past.** Drag the timeline and the whole screen goes back, second by second
  for an hour. Every incident keeps what was running before, during and after it.
  Charts reach back 30 days and show what is usual for your machine.
- **Your theme.** Colors follow Omarchy, light and dark. Status colors can be
  switched off for a black and white desktop.
- **Servers, sites, services.** Remote machines, HTTP checks with uptime and
  certificate age, failed systemd units, unhealthy containers, the battery,
  failing disks.
- **It cleans up after itself.** Everything it stores is at most 30 days old and
  100 MB in size.

## Install

Made for [Omarchy](https://omarchy.org) (Arch, Hyprland, Quickshell); the service
and the terminal version run on any Linux with glibc.

```sh
curl -fsSL https://raw.githubusercontent.com/SargeraSSS/eyemon/main/install.sh | bash
omarchy plugin enable sargerasss.eyemon --section right
```

The first line installs `eyemon` for your user, without sudo, and starts its
service. The second puts the eye in the bar. Outside Omarchy, open the window
with `qs -n -d -p ~/.local/share/eyemon/ui/shell.qml`; it needs
[Quickshell](https://quickshell.org).

- **Update:** run the first line again.
- **Remove:** `omarchy plugin disable sargerasss.eyemon`, then the first line with
  `| bash -s -- --uninstall`. Your config and history stay.
- **Watch a server:** see [eyemon-agent](#eyemon-agent).

The spinning logo needs a [Nerd Font](https://www.nerdfonts.com); without one you
get the eye in characters instead.

## The window

It opens on the monitor you are not working on. **Calm** is the eye, four numbers
and one sentence. **Overview** is everything. **Investigation** is one metric over
the whole screen.

![One metric over the whole screen](assets/investigation.png)

| Key | Action |
| --- | --- |
| `1` `2` `3`, `Tab` | calm, overview, investigation |
| `C` `G` `M` `N` `D` | investigate the CPU, GPU, memory, network, disks |
| `←` `→` | back and forward 10 s, with `Shift` a minute |
| `Home`, `End` | an hour ago, now |
| `+` `-` | shorter or longer charts |
| `↑` `↓`, `Enter`, `X` | choose an app, open its menu, close it |
| `S` | next art: eye, characters, logo |
| `U` | mute notifications |
| `R`, `W` | game reports, the week |
| `Ctrl+K`, `/` | all commands |
| `F11`, `Ctrl+Q` | full screen, quit |

## Settings

The widget and the window share `~/.config/eyemon/ui.json`, which the commands on
`Ctrl+K` change for you:

```json
{ "skin": "eye", "statusColors": true, "sound": false, "monitor": "", "fps": 30 }
```

The service reads `~/.config/eyemon/config.toml`. `eyemon check-config` validates
it; thresholds come from [presets](TERMINAL.md#presets).

```toml
preset = "balanced"
notifications = true

[history]
days = 30
max_mb = 100
```

Notifications come only when something is critical or down, with the buttons
"Open" and "Mute for 1 hour".

## Privacy and cost

Nothing leaves your machine: eyemon connects only to the servers and sites you
configure. The service takes about 1 % of one core and 50 MB of memory. The eye
costs 0.4 ms of an RTX 3060 per full HD frame, slows down while a game fills the
other screen, and draws nothing when it is hidden.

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

## In the terminal

`eyemon` without arguments is the original terminal monitor, handy over SSH:
[TERMINAL.md](TERMINAL.md).

## Development

```sh
cargo test --workspace
node ui/tests/arrangement.mjs && node ui/tests/parts.mjs
sh ui/shaders/build.sh
eyemon serve --simulate storm --socket /tmp/eyemon-demo.sock
EYEMON_SOCKET=/tmp/eyemon-demo.sock qs -p ui/shell.qml
```

`eyemon-core` is the pure logic, `eyemon-sources` reads the system, `eyemon` holds
the service and the terminal version, `eyemon-agent` and `eyemon-proto` are for
servers. `ui/` is the Omarchy plugin and the window; run `ui/shaders/build.sh`
after changing a shader. The service talks JSON lines over
`$XDG_RUNTIME_DIR/eyemon.sock`.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
