"""Draws RustySweep's icon from one set of shapes and writes the files the project uses:

    assets/rustysweep-256.png   the icon the add-on list shows
    assets/rustysweep.ico       what the exe embeds (16 ... 256 px)
    tools/icon-proof.png        a strip of the same icon at 256, 64, 48, 32, 24 and 16 px, for tuning

Run from the repository root: python tools/make_icon.py

The mark is the fan broom on the blue tile the three apps share (Atonacht's note and
RustyWallpaper's mark use the same wash): a rounded tile washed from #8BD3FF at the top to
#3F8FE8 at the bottom, a white broom with its handle pointing to the upper right and three
rounded petals fanning out to the lower left, and a small four-point sparkle. All geometry
is written in a 512-unit tile; each size is drawn at 4x and reduced with LANCZOS.
"""

from __future__ import annotations

import math
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"

TOP = (139, 211, 255)   # #8BD3FF
BOTTOM = (63, 143, 232)  # #3F8FE8
WHITE = (255, 255, 255, 255)
SS = 4                    # supersampling factor on top of the target side


def gradient(side: int) -> Image.Image:
    col = Image.new("RGB", (1, side))
    for y in range(side):
        t = y / max(1, side - 1)
        col.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM)))
    return col.resize((side, side))


def tile(side: int) -> Image.Image:
    mask = Image.new("L", (side, side), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, side - 1, side - 1], radius=round(116 * side / 512), fill=255)
    img = gradient(side)
    img.putalpha(mask)
    return img


def rounded_rect_points(x0, y0, x1, y1, r, steps=16):
    """Clockwise outline of a rounded rectangle, corner arcs included."""
    r = min(r, (x1 - x0) / 2, (y1 - y0) / 2)
    pts = []
    for cx, cy, a0, a1 in (
        (x1 - r, y0 + r, -90, 0),
        (x1 - r, y1 - r, 0, 90),
        (x0 + r, y1 - r, 90, 180),
        (x0 + r, y0 + r, 180, 270),
    ):
        for s in range(steps + 1):
            a = math.radians(a0 + (a1 - a0) * s / steps)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def rotated(draw, rect, degrees, pivot, k):
    """An SVG-style rounded rect: local box (x0, y0, x1, y1, r), rotated about the pivot."""
    x0, y0, x1, y1, r = rect
    a = math.radians(degrees)
    ca, sa = math.cos(a), math.sin(a)
    out = []
    for px, py in rounded_rect_points(x0, y0, x1, y1, r):
        out.append((pivot[0] + (px * ca - py * sa) * k, pivot[1] + (px * sa + py * ca) * k))
    draw.polygon(out, fill=WHITE)


def sparkle_points(cx, cy, r, steps=28):
    """A four-point sparkle: four quadratic arcs bowed towards the centre."""
    ends = [(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)]
    pts = []
    for i in range(4):
        (x0, y0), (x1, y1) = ends[i], ends[(i + 1) % 4]
        for s in range(steps):
            t = s / steps
            u = 1 - t
            pts.append((u * u * x0 + 2 * u * t * cx + t * t * x1,
                        u * u * y0 + 2 * u * t * cy + t * t * y1))
    return pts


def draw(side: int = 512) -> Image.Image:
    """The icon at `side` px: the tile, the fan broom, the sparkle."""
    s = side * SS
    k = s / 512.0
    icon = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    icon.alpha_composite(tile(s))

    d = ImageDraw.Draw(icon)
    pivot = (268 * k, 262 * k)
    rotated(d, (-10, -14, 140, 14, 14), -42, pivot, k)   # handle
    rotated(d, (0, -22, 176, 22, 22), 96, pivot, k)      # bristle petals
    rotated(d, (0, -24, 196, 24, 24), 122, pivot, k)
    rotated(d, (0, -23, 182, 23, 23), 148, pivot, k)
    d.polygon([(x * k, y * k) for x, y in sparkle_points(392, 384, 36)], fill=WHITE)
    return icon.resize((side, side), Image.Resampling.LANCZOS)


def main():
    ASSETS.mkdir(exist_ok=True)
    icon = draw(1024)
    png = icon.resize((256, 256), Image.Resampling.LANCZOS)
    png.save(ASSETS / "rustysweep-256.png", optimize=True)
    ico_sizes = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
    png.save(ASSETS / "rustysweep.ico", sizes=ico_sizes)
    proof = Image.new("RGBA", (256 + 64 + 48 + 32 + 24 + 16 + 60, 256), (30, 30, 30, 255))
    x = 5
    for s in (256, 64, 48, 32, 24, 16):
        im = png.resize((s, s), Image.Resampling.LANCZOS)
        proof.paste(im, (x, 5), im)
        x += s + 10
    proof.save(ROOT / "tools" / "icon-proof.png")
    print("wrote", ASSETS / "rustysweep-256.png", "and", ASSETS / "rustysweep.ico")


if __name__ == "__main__":
    main()
