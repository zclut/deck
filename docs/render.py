"""Paint deck frames (from `cargo test shots -- --ignored`) as PNG / GIF.

    DECK_SHOTS=docs/frames cargo test shots -- --ignored
    python3 docs/render.py docs/frames docs

Needs Pillow and JetBrainsMono Nerd Font.
"""

import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont

FONT_DIRS = [os.path.expanduser("~/Library/Fonts"), "/Library/Fonts", os.path.expanduser("~/.local/share/fonts")]

FALLBACK_FONTS = ["/System/Library/Fonts/Menlo.ttc", "/System/Library/Fonts/Apple Symbols.ttf", "/System/Library/Fonts/SFNSMono.ttf"]

BG = (26, 27, 38)
FG = (192, 202, 245)
ANSI = {
    "Black": (21, 22, 30), "Red": (247, 118, 142), "Green": (158, 206, 106), "Yellow": (224, 175, 104),
    "Blue": (122, 162, 247), "Magenta": (187, 154, 247), "Cyan": (125, 207, 255), "Gray": (169, 177, 214),
    "DarkGray": (65, 72, 104), "LightRed": (255, 137, 157), "LightGreen": (185, 240, 125),
    "LightYellow": (255, 199, 119), "LightBlue": (141, 176, 255), "LightMagenta": (199, 168, 255),
    "LightCyan": (164, 218, 255), "White": (192, 202, 245),
}
ORDER = ["Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "Gray",
         "DarkGray", "LightRed", "LightGreen", "LightYellow", "LightBlue", "LightMagenta", "LightCyan", "White"]


def font(name, size):
    for d in FONT_DIRS:
        p = os.path.join(d, name)
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    sys.exit(f"font {name} not found")


def rgb(c, default):
    if c is None:
        return default
    if isinstance(c, str):
        return ANSI[c]
    if isinstance(c, list):
        return tuple(c)
    if c < 16:
        return ANSI[ORDER[c]]
    if c < 232:
        c -= 16
        steps = [0, 95, 135, 175, 215, 255]
        return (steps[c // 36], steps[c // 6 % 6], steps[c % 6])
    v = 8 + (c - 232) * 10
    return (v, v, v)


def glyph(font, ch):
    m = font.getmask(ch)
    return (m.size, bytes(m))


def mix(a, b, t):
    return tuple(round(x * (1 - t) + y * t) for x, y in zip(a, b))


class Painter:
    def __init__(self, cols, rows, size):
        self.reg = font("JetBrainsMonoNerdFont-Regular.ttf", size)
        self.bold = font("JetBrainsMonoNerdFont-Bold.ttf", size)
        asc, desc = self.reg.getmetrics()
        self.cw = round(self.reg.getlength("M"))
        # Glyphs the Nerd Font lacks (✻ ✦ ↺ …) come from system fonts.
        self.fallbacks = [ImageFont.truetype(p, size) for p in FALLBACK_FONTS if os.path.exists(p)]
        self.missing = glyph(self.reg, "\U0010fffd")
        self.cache = {}
        self.ch = asc + desc
        self.pad = size * 2
        self.bar = round(size * 2.2)
        self.cols, self.rows = cols, rows
        self.w = cols * self.cw + self.pad * 2
        self.h = rows * self.ch + self.pad + self.bar + self.pad // 2

    def pick(self, sym, bold):
        main = self.bold if bold else self.reg
        if sym.isascii():
            return main
        if sym not in self.cache:
            font = main
            if glyph(self.reg, sym) == self.missing:
                font = next((fb for fb in self.fallbacks if glyph(fb, sym) != glyph(fb, "\U0010fffd")), main)
            self.cache[sym] = font
        f = self.cache[sym]
        return main if f is self.reg else f

    def frame(self, rows):
        img = Image.new("RGB", (self.w, self.h), BG)
        d = ImageDraw.Draw(img)
        # Window bar with the three dots.
        r = self.bar // 5
        for i, col in enumerate([(255, 95, 86), (255, 189, 46), (39, 201, 63)]):
            cx = self.pad + i * r * 3 + r
            cy = self.bar // 2 + self.pad // 4
            d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=col)
        ox, oy = self.pad, self.bar + self.pad // 2
        for y, row in enumerate(rows):
            for x, (sym, fg, bg, bold, dim, italic, rev, und) in enumerate(row):
                f, b = rgb(fg, FG), rgb(bg, BG)
                if rev:
                    f, b = b, f
                if dim:
                    f = mix(f, b, 0.45)
                px, py = ox + x * self.cw, oy + y * self.ch
                if b != BG:
                    d.rectangle([px, py, px + self.cw - 1, py + self.ch - 1], fill=b)
                if sym.strip():
                    d.text((px, py), sym, font=self.pick(sym, bold), fill=f)
                if und:
                    d.line([px, py + self.ch - 2, px + self.cw, py + self.ch - 2], fill=f)
        return img


def rounded(img, radius):
    mask = Image.new("L", img.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, img.size[0] - 1, img.size[1] - 1], radius, fill=255)
    out = Image.new("RGBA", img.size)
    out.paste(img, (0, 0), mask)
    return out


def main(src, dst):
    for name in ["hero", "palette", "commit", "automations"]:
        data = json.load(open(os.path.join(src, f"{name}.json")))
        p = Painter(data["cols"], data["rows"], 28)
        img = rounded(p.frame(data["frames"][0]["rows"]), 24)
        img.save(os.path.join(dst, f"{name}.png"), optimize=True)
        print("wrote", name, img.size)

    data = json.load(open(os.path.join(src, "demo.json")))
    p = Painter(data["cols"], data["rows"], 14)
    frames = [p.frame(f["rows"]) for f in data["frames"]]
    durations = [f["ms"] for f in data["frames"]]
    gif = [f.quantize(colors=255, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE) for f in frames]
    gif[0].save(os.path.join(dst, "demo.gif"), save_all=True, append_images=gif[1:], duration=durations,
                loop=0, optimize=True, disposal=1)
    print("wrote demo.gif", frames[0].size, len(frames), "frames")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
