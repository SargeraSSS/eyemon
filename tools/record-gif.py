#!/usr/bin/env python3
"""Records a GIF of eyemon without a screen: runs it in a detached tmux
session, captures the pane with its colors many times a second, draws each
capture with a monospace font and joins the frames with ffmpeg.

    tools/record-gif.py OUT.gif --theme PATH/colors.toml [--script NAME]

Only `--simulate` runs are recorded, so no real host data ends up in the GIF.
Needs tmux, ffmpeg, Pillow and a release build (cargo build --release).
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target" / "release" / "eyemon"
SESSION = "eyemon-gif"
SGR = re.compile(r"\x1b\[([0-9;:]*)m")

# Steps: (seconds, record them?, keys to send after them).
SCRIPTS = {
    # Calm, the CPU overheats (alert, then critical with tears), then zen.
    "tour": (
        "overheat",
        [
            (3.0, True, None),
            (20.0, False, None),
            (4.0, True, None),
            (22.0, False, None),
            (6.0, True, "z"),
            (6.0, True, None),
        ],
    ),
    "zen": ("calm", [(0.5, False, "z"), (8.0, True, None)]),
    # The skins through a storm, full screen: the calm eye, the fire calm,
    # in alert (a slow api, sparks from the traffic) and out (the api is
    # down), the bonsai dropping its leaves, and the closed eye.
    "skins": (
        "storm",
        [
            (1.0, False, "e"),
            (3.0, True, "w"),
            (5.0, True, None),
            (9.0, False, None),
            (4.0, True, None),
            (10.0, False, None),
            (5.0, True, "w"),
            (6.0, True, "w"),
            (3.0, True, None),
        ],
    ),
}

BASIC = [
    (0, 0, 0), (205, 49, 49), (13, 188, 121), (229, 229, 16),
    (36, 114, 200), (188, 63, 188), (17, 168, 205), (229, 229, 229),
    (102, 102, 102), (241, 76, 76), (35, 209, 139), (245, 245, 67),
    (59, 142, 234), (214, 112, 214), (41, 184, 219), (255, 255, 255),
]


def xterm256(n):
    if n < 16:
        return BASIC[n]
    if n < 232:
        n -= 16
        steps = [0, 95, 135, 175, 215, 255]
        return (steps[n // 36], steps[(n // 6) % 6], steps[n % 6])
    v = 8 + (n - 232) * 10
    return (v, v, v)


def theme_colors(path):
    text = Path(path).read_text()

    def color(key, fallback):
        m = re.search(rf'^{key}\s*=\s*"#([0-9a-fA-F]{{6}})"', text, re.M)
        return tuple(int(m.group(1)[i : i + 2], 16) for i in (0, 2, 4)) if m else fallback

    return color("background", (0, 0, 0)), color("foreground", (220, 220, 220))


def parse(line, fg0, bg0):
    """Cells of one captured line: (char, fg, bg)."""
    cells, fg, bg, pos = [], fg0, bg0, 0
    for m in SGR.finditer(line):
        cells += [(c, fg, bg) for c in line[pos : m.start()]]
        pos = m.end()
        codes = [int(c) if c else 0 for c in re.split("[;:]", m.group(1))] or [0]
        i = 0
        while i < len(codes):
            c = codes[i]
            if c == 0:
                fg, bg = fg0, bg0
            elif c in (38, 48) and i + 1 < len(codes):
                if codes[i + 1] == 2 and i + 4 < len(codes):
                    rgb = tuple(codes[i + 2 : i + 5])
                    i += 4
                elif codes[i + 1] == 5 and i + 2 < len(codes):
                    rgb = xterm256(codes[i + 2])
                    i += 2
                else:
                    rgb = None
                if rgb is not None:
                    fg, bg = (rgb, bg) if c == 38 else (fg, rgb)
            elif c == 39:
                fg = fg0
            elif c == 49:
                bg = bg0
            elif 30 <= c <= 37:
                fg = BASIC[c - 30]
            elif 90 <= c <= 97:
                fg = BASIC[c - 90 + 8]
            elif 40 <= c <= 47:
                bg = BASIC[c - 40]
            i += 1
    cells += [(c, fg, bg) for c in line[pos:]]
    return cells


def tmux(*args, check=True):
    return subprocess.run(["tmux", *args], check=check, capture_output=True, text=True).stdout


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--theme", required=True, help="an Omarchy colors.toml")
    ap.add_argument("--script", choices=SCRIPTS, default="tour")
    ap.add_argument("--size", default="120x36")
    ap.add_argument("--fps", type=int, default=10)
    ap.add_argument("--font", default="/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf")
    ap.add_argument("--font-size", type=int, default=14)
    args = ap.parse_args()

    if not BIN.exists():
        sys.exit(f"build first: cargo build --release ({BIN} is missing)")
    cols, rows = map(int, args.size.split("x"))
    scenario, steps = SCRIPTS[args.script]
    bg0, fg0 = theme_colors(args.theme)

    work = Path(tempfile.mkdtemp(prefix="eyemon-gif-"))
    (work / "cfg" / "eyemon").mkdir(parents=True)
    (work / "cfg" / "eyemon" / "config.toml").write_text(
        f'theme = "{Path(args.theme).resolve()}"\nnotifications = false\n'
    )
    env = (
        f"env -i HOME={work} PATH=/usr/bin:/bin TERM=tmux-256color COLORTERM=truecolor "
        f"XDG_CONFIG_HOME={work}/cfg XDG_STATE_HOME={work}/state "
    )
    tmux("kill-session", "-t", SESSION, check=False)
    tmux(
        "new-session", "-d", "-s", SESSION, "-x", str(cols), "-y", str(rows),
        f"{env}{BIN} --simulate {scenario} --no-notify",
    )
    tmux("set-option", "-t", SESSION, "status", "off")
    time.sleep(1.5)

    captures = []
    try:
        for seconds, record, keys in steps:
            end = time.monotonic() + seconds
            nxt = time.monotonic()
            if not record:
                time.sleep(seconds)
            while record and time.monotonic() < end:
                captures.append(tmux("capture-pane", "-e", "-p", "-t", SESSION))
                nxt += 1 / args.fps
                time.sleep(max(0, nxt - time.monotonic()))
            if keys:
                tmux("send-keys", "-t", SESSION, keys)
    finally:
        tmux("kill-session", "-t", SESSION, check=False)

    font = ImageFont.truetype(args.font, args.font_size)
    left, top, right, bottom = font.getbbox("M")
    cw, ch = font.getlength("M"), int(args.font_size * 1.25)
    width, height = int(cw * cols) + 16, ch * rows + 16
    frames = work / "frames"
    frames.mkdir()
    for n, cap in enumerate(captures):
        img = Image.new("RGB", (width, height), bg0)
        d = ImageDraw.Draw(img)
        for y, line in enumerate(cap.split("\n")[:rows]):
            for x, (c, fg, bg) in enumerate(parse(line, fg0, bg0)[:cols]):
                px, py = 8 + x * cw, 8 + y * ch
                if bg != bg0:
                    d.rectangle([px, py, px + cw, py + ch], fill=bg)
                if c != " ":
                    d.text((px, py + (ch - (bottom - top)) / 2 - top), c, font=font, fill=fg)
        img.save(frames / f"{n:04d}.png")

    subprocess.run(
        [
            "ffmpeg", "-loglevel", "error", "-y", "-framerate", str(args.fps),
            "-i", str(frames / "%04d.png"),
            "-vf", "split[a][b];[a]palettegen=max_colors=128:stats_mode=diff[p];"
            "[b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle",
            args.out,
        ],
        check=True,
    )
    shutil.rmtree(work)
    print(f"{args.out}: {len(captures)} frames, {os.path.getsize(args.out) / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
