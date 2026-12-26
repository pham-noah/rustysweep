"""Draws RustySweep's icon from one set of shapes and writes the files the project uses:

    assets/rustysweep-256.png   the icon the add-on list shows
    assets/rustysweep.ico       what the exe embeds (16 ... 256 px)
    tools/icon-proof.png        a strip of the same icon at 256, 64, 48, 32, 24 and 16 px, for tuning

Run from the repository root: python tools/make_icon.py

The look matches the rustyfiles family: a dark rounded plate, a glyph with weight, one point of
light. The glyph is a push broom sweeping the cache away: a light handle seated in a steel collar,
a solid root of teal bristles cut into four strands with round tips, and a two-star sparkle
lifted to the right.
"""

from __future__ import annotations

import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
S = 1024  # drawn big and reduced, which is where the smooth edges come from
LANCZOS = Image.Resampling.LANCZOS


def lerp(a, b, t):
    return a + (b - a) * t


def mix(c1, c2, t):
    t = min(1.0, max(0.0, t))
    return tuple(round(lerp(a, b, t)) for a, b in zip(c1, c2))


def layer():
    return Image.new("RGBA", (S, S), (0, 0, 0, 0))


def rounded_rect_mask(box, radius):
    m = Image.new("L", (S, S), 0)
    ImageDraw.Draw(m).rounded_rectangle(box, radius=radius, fill=255)
    return m


def vertical_gradient(top, bottom, y0, y1):
    img = layer()
    d = ImageDraw.Draw(img)
    for y in range(int(y0), int(y1) + 1):
        t = (y - y0) / max(1.0, y1 - y0)
        d.line([(0, y), (S, y)], fill=(*mix(top, bottom, t), 255))
    return img


TILE_BOX = (72, 72, 952, 952)
TILE_RADIUS = 204
TILE_TOP = (48, 52, 58)
TILE_BOTTOM = (9, 10, 12)

# broom frame: u runs down the handle from its top end, v across it (degrees are in image space)
ORIGIN = (712.0, 160.0)
THETA = math.radians(123.0)
DU = (math.cos(THETA), math.sin(THETA))
DV = (-DU[1], DU[0])


def bp(u, v):
    return (ORIGIN[0] + DU[0] * u + DV[0] * v, ORIGIN[1] + DU[1] * u + DV[1] * v)


HANDLE_W = 56.0
HANDLE_END = 500.0
COLLAR_U0, COLLAR_U1, COLLAR_W = 452.0, 520.0, 110.0
ROOT_U0, ROOT_U1 = 520.0, 556.0
STRAND_U0, STRAND_UB = 556.0, 656.0
HALF_TOP, HALF_BOTTOM = 150.0, 232.0
STRANDS = 4
GAP = 15.0

HANDLE = (212, 220, 224)
HANDLE_SHADE = (164, 176, 182)
STEEL = (146, 158, 164)
STEEL_LIGHT = (186, 197, 202)
STEEL_SHADE = (104, 116, 122)
SEAM = (56, 64, 68)
TEAL_LIGHT = (134, 246, 230)
TEAL = (38, 212, 190)
TEAL_DEEP = (22, 168, 152)
SPARKLE = (170, 250, 238)


def quad(u0, v00, v01, u1, v10, v11):
    return [bp(u0, v00), bp(u0, v01), bp(u1, v11), bp(u1, v10)]


def sparkle_layer(center, half, alpha=255):
    img = layer()
    d = ImageDraw.Draw(img)
    cx, cy = center
    thin = half * 0.27
    d.polygon(
        [(cx, cy - half), (cx + thin, cy - thin), (cx + half, cy), (cx + thin, cy + thin),
         (cx, cy + half), (cx - thin, cy + thin), (cx - half, cy), (cx - thin, cy - thin)],
        fill=(*SPARKLE, alpha),
    )
    return img


def draw():
    tile_mask = rounded_rect_mask(TILE_BOX, TILE_RADIUS)

    def inside(lay):
        return Image.composite(lay, layer(), tile_mask)

    icon = layer()
    plate = vertical_gradient(TILE_TOP, TILE_BOTTOM, TILE_BOX[1], TILE_BOX[3])
    icon.paste(plate, (0, 0), tile_mask)

    # a thin rim of light around the plate, even all the way round
    rim = layer()
    ImageDraw.Draw(rim).rounded_rectangle((75, 75, 949, 949), radius=TILE_RADIUS - 3, outline=(255, 255, 255, 40), width=8)
    icon = Image.alpha_composite(icon, inside(rim))

    # a quiet teal warmth behind the bristles only
    warm = layer()
    wd = ImageDraw.Draw(warm)
    for i in range(48, 0, -1):
        r = 330 * i / 48
        wd.ellipse([410 - r, 700 - r, 410 + r, 700 + r], fill=(24, 170, 152, round(58 * (1 - i / 48) ** 2)))
    icon = Image.alpha_composite(icon, inside(warm))

    d = ImageDraw.Draw(icon)

    # ---- bristles (behind everything): a solid root band, then four strands with round tips
    mask = Image.new("L", (S, S), 0)
    md = ImageDraw.Draw(mask)
    md.polygon(quad(ROOT_U0, -COLLAR_W + 2, COLLAR_W - 2, ROOT_U1, -HALF_TOP, HALF_TOP), fill=255)
    span = 2 * HALF_BOTTOM
    strand_w = (span - GAP * (STRANDS - 1)) / STRANDS
    corner = 9.0
    for i in range(STRANDS):
        v0b = -HALF_BOTTOM + i * (strand_w + GAP)
        v1b = v0b + strand_w
        v0t = lerp(-HALF_TOP, HALF_TOP, i / STRANDS) + GAP / 2
        v1t = lerp(-HALF_TOP, HALF_TOP, (i + 1) / STRANDS) - GAP / 2
        md.polygon(quad(STRAND_U0, v0t, v1t, STRAND_UB, v0b, v1b), fill=255)
        # each strand is cut flat with just its corners rounded, like a broom's bristle block
        for vv in (v0b, v1b):
            c = bp(STRAND_UB, vv)
            md.ellipse([c[0] - corner, c[1] - corner, c[0] + corner, c[1] + corner], fill=255)
    y0 = bp(ROOT_U0, 0)[1]
    y1 = max(bp(STRAND_UB, -HALF_BOTTOM)[1], bp(STRAND_UB, HALF_BOTTOM)[1])
    grad = layer()
    gd = ImageDraw.Draw(grad)
    for y in range(int(min(y0, y1)) - 40, int(max(y0, y1)) + 40):
        t = (y - min(y0, y1)) / max(1.0, abs(y1 - y0))
        c = mix(TEAL_LIGHT, TEAL, t / 0.5) if t < 0.5 else mix(TEAL, TEAL_DEEP, (t - 0.5) / 0.5)
        gd.line([(0, y), (S, y)], fill=(*c, 255))
    icon.paste(grad, (0, 0), mask)

    # ---- handle: a light capsule, slightly shaded along its lower-right flank
    a, b = bp(0, 0), bp(HANDLE_END, 0)
    half = HANDLE_W / 2
    d.line([a, b], fill=(*HANDLE, 255), width=round(HANDLE_W))
    for p in (a, b):
        d.ellipse([p[0] - half, p[1] - half, p[0] + half, p[1] + half], fill=(*HANDLE, 255))
    pa = (a[0] + DV[0] * 14, a[1] + DV[1] * 14)
    pb = (b[0] + DV[0] * 14, b[1] + DV[1] * 14)
    d.line([pa, pb], fill=(*HANDLE_SHADE, 255), width=round(HANDLE_W / 3))
    r = HANDLE_W / 6
    for p in (pa, pb):
        d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=(*HANDLE_SHADE, 255))

    # ---- steel collar over the handle's end: the socket
    # its face is lit, its upper edge is a dark seam, its lower edge falls into shade
    d.polygon(quad(COLLAR_U0, -COLLAR_W, COLLAR_W, COLLAR_U1, -COLLAR_W, COLLAR_W), fill=(*STEEL, 255))
    for uc in (COLLAR_U0, COLLAR_U1):
        for vv in (-COLLAR_W + 12, COLLAR_W - 12):
            p = bp(uc, vv)
            d.ellipse([p[0] - 13, p[1] - 13, p[0] + 13, p[1] + 13], fill=(*STEEL, 255))
    # lit face
    d.polygon(quad(COLLAR_U0 + 16, -COLLAR_W + 10, COLLAR_W - 46, COLLAR_U1 - 12, -COLLAR_W + 8, COLLAR_W - 48), fill=(*STEEL_LIGHT, 255))
    # the seam where the handle enters, and the shaded lower lip
    e0, e1 = bp(COLLAR_U0 + 2, -COLLAR_W + 4), bp(COLLAR_U0 + 2, COLLAR_W - 4)
    d.line([e0, e1], fill=(*SEAM, 255), width=11)
    s0, s1 = bp(COLLAR_U1 - 2, -COLLAR_W + 4), bp(COLLAR_U1 - 2, COLLAR_W - 4)
    d.line([s0, s1], fill=(*STEEL_SHADE, 255), width=10)

    # ---- sparkle: one big star and a smaller one, same hue, to the right
    big_c, small_c = (704, 716), (796, 632)
    icon = Image.alpha_composite(icon, inside(sparkle_layer(big_c, 62).filter(ImageFilter.GaussianBlur(20)).point(lambda v: int(v * 0.5))))
    icon = Image.alpha_composite(icon, sparkle_layer(big_c, 62))
    icon = Image.alpha_composite(icon, sparkle_layer(small_c, 38, 240))
    return icon


def main():
    ASSETS.mkdir(exist_ok=True)
    png = draw().resize((256, 256), LANCZOS)
    png.save(ASSETS / "rustysweep-256.png")
    ico_sizes = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
    png.save(ASSETS / "rustysweep.ico", sizes=ico_sizes)
    proof = Image.new("RGBA", (256 + 64 + 48 + 32 + 24 + 16 + 60, 256), (30, 30, 30, 255))
    x = 5
    for s in (256, 64, 48, 32, 24, 16):
        im = png.resize((s, s), LANCZOS)
        proof.paste(im, (x, 5), im)
        x += s + 10
    proof.save(ROOT / "tools" / "icon-proof.png")
    print("wrote", ASSETS / "rustysweep-256.png", "and", ASSETS / "rustysweep.ico")


if __name__ == "__main__":
    main()
