#!/usr/bin/env bash
# Installs, updates or removes eyemon.
#
#   curl -fsSL https://raw.githubusercontent.com/SargeraSSS/eyemon/main/install.sh | bash
#   ... | bash -s -- --agent [--host NAME]   # eyemon-agent as a systemd service (sudo)
#   ... | bash -s -- --uninstall [--agent]
#
# The monitor goes to ~/.local/bin without sudo. The latest release is used
# (checked against its SHA-256); without one, eyemon is built from source with
# cargo. Run it again to update. Your config and history are never touched.

set -euo pipefail

REPO=SargeraSSS/eyemon
DOWNLOAD=${EYEMON_DOWNLOAD:-https://github.com/$REPO/releases/latest/download}
SOURCE=${EYEMON_SOURCE:-https://github.com/$REPO}
BIN_DIR=${EYEMON_BIN_DIR:-$HOME/.local/bin}
APP_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/applications
AGENT_BIN=/usr/local/bin/eyemon-agent
AGENT_DIR=/etc/eyemon-agent
AGENT_UNIT=/etc/systemd/system/eyemon-agent.service
MONITOR_FILES=(eyemon eyemon-open eyemon-wallpaper)
UNIT=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/eyemon.service
PLUGIN=sargerasss.eyemon
PLUGIN_DIR=$HOME/.config/omarchy/plugins/$PLUGIN
UI_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/eyemon/ui

if [[ -t 1 ]]; then bold=$'\033[1;34m' red=$'\033[1;31m' off=$'\033[0m'; else bold="" red="" off=""; fi
say() { printf '%s==>%s %s\n' "$bold" "$off" "$*"; }
note() { printf '    %s\n' "$*"; }
die() {
  printf '%serror:%s %s\n' "$red" "$off" "$*" >&2
  exit 1
}

usage() {
  sed -n '2,11s/^# \{0,1\}//p' "$0" 2>/dev/null || true
  cat <<'EOF'
Options:
  --agent         install eyemon-agent (systemd service) instead of the monitor
  --host NAME     with --agent: the name or IP eyemon will connect to
  --uninstall     remove what this script installed (config and history stay)
  --from-source   build with cargo even if a release exists
EOF
}

agent=0 uninstall=0 from_source=0 host=""
while (($#)); do
  case $1 in
    --agent) agent=1 ;;
    --uninstall) uninstall=1 ;;
    --from-source) from_source=1 ;;
    --host)
      [[ $# -ge 2 ]] || die "--host needs a value"
      host=$2
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
  shift
done

[[ $(uname -s) == Linux ]] || die "eyemon runs on Linux only"

as_root() {
  if [[ $EUID -eq 0 ]]; then
    "$@"
  elif command -v sudo >/dev/null; then
    sudo "$@"
  else
    die "this needs root: run it as root or install sudo"
  fi
}

is_ours() { [[ -d $1 && ! -L $1 ]] && grep -qs "\"$PLUGIN\"" "$1/manifest.json"; }

has_systemd() { [[ -d /run/systemd/system ]] && command -v systemctl >/dev/null; }

# ---------------------------------------------------------------- uninstall

if ((uninstall)); then
  if ((agent)); then
    say "Removing eyemon-agent"
    if has_systemd && systemctl list-unit-files eyemon-agent.service >/dev/null 2>&1; then
      as_root systemctl disable --now eyemon-agent.service 2>/dev/null || true
    fi
    as_root rm -f "$AGENT_BIN" "$AGENT_UNIT"
    has_systemd && as_root systemctl daemon-reload || true
    note "kept $AGENT_DIR (certificate, key, token): remove it yourself if you want"
  else
    if has_systemd && [[ -f $UNIT ]]; then
      say "Stopping the eyemon service"
      systemctl --user disable --now eyemon.service 2>/dev/null || true
      rm -f "$UNIT"
      systemctl --user daemon-reload || true
    fi
    for dir in "$PLUGIN_DIR" "$UI_DIR"; do
      if is_ours "$dir"; then
        say "Removing $dir"
        rm -rf "$dir"
      fi
    done
    if command -v omarchy >/dev/null; then
      note "if the eye is still in the bar: omarchy plugin disable $PLUGIN"
    fi
    say "Removing eyemon from $BIN_DIR"
    for f in "${MONITOR_FILES[@]}"; do rm -f "$BIN_DIR/$f"; done
    rm -f "$APP_DIR/eyemon.desktop"
    note "kept your config (~/.config/eyemon) and history (~/.local/state/eyemon)"
  fi
  exit 0
fi

# ---------------------------------------------------------------- get files

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

case $(uname -m) in
  x86_64 | amd64) target=x86_64-unknown-linux-gnu ;;
  aarch64 | arm64) target=aarch64-unknown-linux-gnu ;;
  *) target="" ;;
esac

fetch() {
  if command -v curl >/dev/null; then
    curl -fsSL --retry 2 -o "$2" "$1"
  elif command -v wget >/dev/null; then
    wget -q -O "$2" "$1"
  else
    die "needs curl or wget"
  fi
}

# Puts the release in $work/pkg; fails quietly if there is none.
from_release() {
  [[ -n $target ]] || return 1
  local name=eyemon-$target
  fetch "$DOWNLOAD/$name.tar.gz" "$work/$name.tar.gz" 2>/dev/null || return 1
  fetch "$DOWNLOAD/$name.tar.gz.sha256" "$work/$name.tar.gz.sha256" ||
    die "the release has no checksum file"
  (cd "$work" && sha256sum --quiet -c "$name.tar.gz.sha256") ||
    die "checksum mismatch for $name.tar.gz: not installing it"
  tar -xzf "$work/$name.tar.gz" -C "$work"
  mv "$work/$name" "$work/pkg"
}

# Builds the same layout as a release in $work/pkg.
build_from_source() {
  command -v git >/dev/null || die "building from source needs git"
  if ! command -v cargo >/dev/null; then
    die "building from source needs Rust 1.89+: 'sudo pacman -S rust' on Arch, or https://rustup.rs"
  fi
  say "Building from source (a few minutes)"
  git clone --quiet --depth 1 "$SOURCE" "$work/src"
  local pkgs=(-p eyemon)
  ((agent)) && pkgs=(-p eyemon-agent)
  (cd "$work/src" && cargo build --quiet --release --locked "${pkgs[@]}") ||
    die "the build failed (on Arch: sudo pacman -S --needed base-devel dbus)"
  mkdir -p "$work/pkg"
  cp "$work/src"/target/release/eyemon* "$work/pkg/" 2>/dev/null || true
  cp -R "$work/src/contrib" "$work/src/ui" "$work/pkg/"
  git -C "$work/src" describe --tags --always >"$work/pkg/VERSION" 2>/dev/null || echo source >"$work/pkg/VERSION"
}

# The binary this install needs; a release built for a newer glibc fails here.
runs() {
  local bin=$work/pkg/eyemon
  ((agent)) && bin=$work/pkg/eyemon-agent
  [[ -x $bin ]] && "$bin" --version >/dev/null 2>&1
}

if ((from_source)); then
  build_from_source
elif from_release; then
  say "Downloaded eyemon $(cat "$work/pkg/VERSION" 2>/dev/null || echo) for $target"
  if ! runs; then
    note "the release does not run here (an older glibc?), building from source instead"
    rm -rf "$work/pkg"
    build_from_source
  fi
else
  note "no release for ${target:-$(uname -m)} yet"
  build_from_source
fi
version=$(cat "$work/pkg/VERSION" 2>/dev/null || echo "")

# ---------------------------------------------------------------- agent

if ((agent)); then
  [[ -x $work/pkg/eyemon-agent ]] || die "no eyemon-agent in the download"
  say "Installing eyemon-agent $version to $AGENT_BIN"
  as_root install -Dm755 "$work/pkg/eyemon-agent" "$AGENT_BIN"
  if as_root test -f "$AGENT_DIR/token"; then
    note "keeping the existing certificate and token in $AGENT_DIR"
    note "for eyemon: the certificate is $AGENT_DIR/cert.pem, the token is in $AGENT_DIR/token"
  else
    say "Creating a certificate and a token in $AGENT_DIR"
    as_root "$AGENT_BIN" init --dir "$AGENT_DIR" --host "${host:-$(hostname -f 2>/dev/null || hostname)}"
  fi
  sed "s|/usr/local/bin/eyemon-agent|$AGENT_BIN|" "$work/pkg/contrib/eyemon-agent.service" >"$work/unit"
  as_root install -Dm644 "$work/unit" "$AGENT_UNIT"
  if has_systemd; then
    as_root systemctl daemon-reload
    as_root systemctl enable eyemon-agent.service >/dev/null 2>&1
    as_root systemctl restart eyemon-agent.service
    say "eyemon-agent is running on port 7300 (systemctl status eyemon-agent)"
  else
    note "no systemd here: start it with 'sudo $AGENT_BIN serve'"
  fi
  note "open 7300/tcp in the firewall, ideally only for your IP"
  exit 0
fi

# ---------------------------------------------------------------- monitor

[[ -x $work/pkg/eyemon ]] || die "no eyemon in the download"
say "Installing eyemon $version to $BIN_DIR"
mkdir -p "$BIN_DIR" "$APP_DIR"
install -m755 "$work/pkg/eyemon" "$BIN_DIR/eyemon"
install -m755 "$work/pkg/contrib/eyemon-open" "$work/pkg/contrib/eyemon-wallpaper" "$BIN_DIR/"
# An absolute path: the app launcher's PATH may not have $BIN_DIR.
sed "s|^Exec=eyemon-open|Exec=$BIN_DIR/eyemon-open|" "$work/pkg/contrib/eyemon.desktop" >"$APP_DIR/eyemon.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$APP_DIR" 2>/dev/null || true

if [[ -d $work/pkg/ui ]]; then
  if command -v omarchy-shell >/dev/null; then UI_DIR=$PLUGIN_DIR; fi
  if [[ -e $UI_DIR || -L $UI_DIR ]] && ! is_ours "$UI_DIR"; then
    note "kept $UI_DIR: it is not a copy made by this script"
  else
    say "Installing the widget and the window to $UI_DIR"
    mkdir -p "${UI_DIR%/*}"
    stage=${UI_DIR%/*}/.eyemon.tmp.$$
    trap 'rm -rf "$work" "$stage"' EXIT
    cp -R "$work/pkg/ui" "$stage"
    rm -rf "$stage/tests" "$UI_DIR"
    mv "$stage" "$UI_DIR"
  fi
fi

if has_systemd; then
  mkdir -p "${UNIT%/*}"
  sed "s|/usr/bin/eyemon|\"$BIN_DIR/eyemon\"|" "$work/pkg/contrib/eyemon.service" >"$UNIT"
  if systemctl --user daemon-reload &&
    systemctl --user enable eyemon.service >/dev/null 2>&1 &&
    systemctl --user restart eyemon.service; then
    say "The eyemon service is running (systemctl --user status eyemon)"
  else
    note "start the service in your session: systemctl --user enable --now eyemon"
  fi
else
  note "no systemd here: start 'eyemon serve' with your session"
fi

found=$(command -v eyemon 2>/dev/null || true)
if [[ :$PATH: != *":$BIN_DIR:"* ]]; then
  note "$BIN_DIR is not in your PATH: add it to run 'eyemon' from a shell"
elif [[ -n $found && $found != "$BIN_DIR/eyemon" ]]; then
  note "another eyemon comes first in PATH: $found (remove it to use this one)"
fi
for tool in jq hyprctl; do
  command -v $tool >/dev/null || note "optional: install $tool for the eyemon-open and eyemon-wallpaper launchers"
done

say "Done: run 'eyemon', or open eyemon from the app launcher"
if [[ -d $PLUGIN_DIR ]]; then
  note "the eye in the bar: omarchy plugin enable $PLUGIN --section right"
fi
if [[ -f $UI_DIR/shell.qml ]]; then
  command -v qs >/dev/null || note "the window needs Quickshell (qs)"
  note "the window: qs -n -d -p $UI_DIR/shell.qml"
fi
if [[ -f ${XDG_CONFIG_HOME:-$HOME/.config}/hypr/bindings.lua ]]; then
  note "a key in ~/.config/hypr/bindings.lua:"
  note "  o.bind(\"SUPER + SHIFT + M\", \"eyemon\", \"eyemon-open\")"
  note "start on a second screen, in ~/.config/hypr/autostart.lua:"
  note "  o.exec_on_start(\"eyemon-open HDMI-A-1\")"
elif [[ -d ${XDG_CONFIG_HOME:-$HOME/.config}/hypr ]]; then
  note "a key in your Hyprland config:"
  note "  bindd = SUPER SHIFT, M, eyemon, exec, eyemon-open"
  note "start on a second screen:"
  note "  exec-once = eyemon-open HDMI-A-1"
fi
note "your config from another machine: scp OLD-HOST:.config/eyemon/config.toml ~/.config/eyemon/"
