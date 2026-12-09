#!/usr/bin/env python3
"""Render Google Play store graphics from the Link Anything brand mark (web/public/icon.svg).

Outputs (into mobile/android/store/graphics/):
  icon-512.png             512x512 hi-res app icon (32-bit PNG, Play requirement)
  feature-graphic.png      1024x500 feature graphic

The glyph geometry mirrors icon.svg (128x128 viewBox) and is rasterized with 4x supersampling.
Requires Pillow.  Usage: python3 render_store_graphics.py
"""
from __future__ import annotations

import math
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

OUT = Path(__file__).resolve().parent.parent / "store" / "graphics"
SS = 4  # supersampling factor

BG = (9, 11, 16)
TILE = (15, 23, 42)
STOPS = [(0.0, (56, 189, 248)), (0.5, (99, 102, 241)), (1.0, (168, 85, 247))]


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def gradient_color(t: float):
    t = max(0.0, min(1.0, t))
    for (t0, c0), (t1, c1) in zip(STOPS, STOPS[1:]):
        if t <= t1:
            return lerp(c0, c1, (t - t0) / (t1 - t0))
    return STOPS[-1][1]


def diagonal_gradient(size: int) -> Image.Image:
    """Gradient along the 12,12 -> 116,116 diagonal of the 128 viewBox, scaled to `size`."""
    img = Image.new("RGB", (size, size))
    px = img.load()
    k = size / 128.0
    start, end = 12 * k, 116 * k
    span = (end - start) * 2
    for y in range(size):
        for x in range(size):
            px[x, y] = gradient_color(((x - start) + (y - start)) / span)
    return img


def glyph(size: int, with_tile: bool) -> Image.Image:
    """Render the icon.svg mark at `size` px (RGBA)."""
    big = size * SS
    k = big / 128.0
    mask = Image.new("L", (big, big), 0)
    d = ImageDraw.Draw(mask)
    stroke = round(8 * k)
    for x, y in ((20, 28), (50, 56)):
        d.rounded_rectangle([x * k, y * k, (x + 58) * k, (y + 44) * k], radius=10 * k, outline=255, width=stroke)
    grad = diagonal_gradient(big)

    out = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    if with_tile:
        tile = Image.new("L", (big, big), 0)
        ImageDraw.Draw(tile).rounded_rectangle([0, 0, big - 1, big - 1], radius=28 * k, fill=255)
        out.paste(Image.new("RGBA", (big, big), TILE + (255,)), (0, 0), tile)
    out.paste(grad, (0, 0), mask)
    dots = ImageDraw.Draw(out)
    for (cx, cy), color in (((49, 50), STOPS[0][1]), ((79, 78), STOPS[2][1])):
        r = 5 * k
        dots.ellipse([cx * k - r, cy * k - r, cx * k + r, cy * k + r], fill=color + (255,))
    return out.resize((size, size), Image.LANCZOS)


def play_icon() -> Image.Image:
    # Play applies its own mask/shadow: deliver a full-bleed square, no transparency.
    size = 512
    icon = Image.new("RGBA", (size, size), TILE + (255,))
    mark = glyph(round(size * 0.86), with_tile=False)
    off = (size - mark.width) // 2
    icon.alpha_composite(mark, (off, off))
    return icon


def find_font(size: int) -> ImageFont.ImageFont:
    for name in ("DejaVuSans-Bold.ttf", "NotoSans-Bold.ttf", "Arial Bold.ttf"):
        try:
            return ImageFont.truetype(name, size)
        except OSError:
            continue
    for path in Path("/usr/share/fonts").rglob("*Bold*.ttf"):
        try:
            return ImageFont.truetype(str(path), size)
        except OSError:
            continue
    return ImageFont.load_default()


def feature_graphic() -> Image.Image:
    w, h = 1024, 500
    img = Image.new("RGBA", (w, h), BG + (255,))
    # Soft brand glows
    glow = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    g = ImageDraw.Draw(glow)
    g.ellipse([-120, -160, 520, 420], fill=(99, 102, 241, 90))
    g.ellipse([620, 180, 1180, 700], fill=(168, 85, 247, 70))
    g.ellipse([380, -220, 820, 200], fill=(56, 189, 248, 45))
    img.alpha_composite(glow.filter(ImageFilter.GaussianBlur(90)))
    # Network lines, like the web auth backdrop (kept clear of the text band)
    lines = ImageDraw.Draw(img)
    colors = [(248, 180, 126, 70), (96, 165, 250, 70), (203, 213, 225, 45), (45, 212, 191, 70)]
    for i, (color, y0) in enumerate(zip(colors, (58, 104, 404, 452))):
        pts = [(x, y0 + 18 * math.sin((x / w) * 6.28 + i)) for x in range(-10, w + 10, 8)]
        lines.line(pts, fill=color, width=3)

    mark = glyph(220, with_tile=True)
    img.alpha_composite(mark, (90, (h - 220) // 2))

    d = ImageDraw.Draw(img)
    d.text((350, 160), "Link Anything", font=find_font(76), fill=(241, 245, 249, 255))
    d.text((354, 262), "Remote desktop · Files · Video", font=find_font(34), fill=(148, 163, 184, 255))
    d.text((354, 312), "LAN · Tailscale · No cloud", font=find_font(30), fill=(56, 189, 248, 255))
    return img


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    play_icon().save(OUT / "icon-512.png", optimize=True)  # Play: 32-bit PNG
    feature_graphic().convert("RGB").save(OUT / "feature-graphic.png", optimize=True)  # 24-bit, no alpha
    for p in sorted(OUT.glob("*.png")):
        with Image.open(p) as im:
            print(f"{p.name}: {im.size[0]}x{im.size[1]} {im.mode}")


if __name__ == "__main__":
    main()
