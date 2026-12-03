"""The two apps' icons: the same Lexi (lexi-desktop/icons/source.png), each
with a neon badge in the empty lower right of the rounded square — a chat
bubble for Lexi Studio, </> for Lexi Code. Drawn with Pillow, supersampled.

    python3 scripts/app-icons.py lexi-desktop/icons/source.png OUT_DIR
    cargo tauri icon OUT_DIR/lexi-studio-1024.png -o …   # then keep the files the
    cargo tauri icon OUT_DIR/lexi-code-1024.png -o …     # apps' tauri.conf.json name
"""
import math
import sys
from PIL import Image, ImageDraw, ImageFilter

SRC, OUT = sys.argv[1], sys.argv[2]
base = Image.open(SRC).convert("RGBA")
W = base.width
CYAN = (34, 211, 238)
VIOLET = (168, 85, 247)
WHITE = (236, 252, 255)
S = 4
CX, CY, R = 772, 772, 122  # the badge


def layer():
    return Image.new("RGBA", (W * S, W * S), (0, 0, 0, 0))


def down(img):
    return img.resize((W, W), Image.LANCZOS)


def glow(img, blur, strength):
    g = img.filter(ImageFilter.GaussianBlur(blur))
    g.putalpha(g.getchannel("A").point(lambda v: min(255, int(v * strength))))
    return g


def gradient_ring(d, width):
    # a ring shading from cyan (upper left) to violet (lower right)
    steps = 180
    for i in range(steps):
        t0, t1 = 2 * math.pi * i / steps, 2 * math.pi * (i + 1.4) / steps
        mix = (math.cos(t0 - math.radians(225)) + 1) / 2  # 1 at upper left
        col = tuple(int(VIOLET[k] + (CYAN[k] - VIOLET[k]) * mix) for k in range(3))
        box = [(CX - R) * S, (CY - R) * S, (CX + R) * S, (CY + R) * S]
        d.arc(box, math.degrees(t0), math.degrees(t1), fill=col + (255,), width=width * S)


def code_glyph(d, col, w):
    s = R * 0.5
    lt = [(CX - s * 0.55, CY - s * 0.62), (CX - s * 1.15, CY), (CX - s * 0.55, CY + s * 0.62)]
    gt = [(CX + s * 0.55, CY - s * 0.62), (CX + s * 1.15, CY), (CX + s * 0.55, CY + s * 0.62)]
    sl = [(CX + s * 0.22, CY - s * 0.8), (CX - s * 0.22, CY + s * 0.8)]
    for pts, c in ((lt, col[0]), (sl, col[1]), (gt, col[0])):
        d.line([(x * S, y * S) for x, y in pts], fill=c + (255,), width=w * S, joint="curve")
        for x, y in (pts[0], pts[-1]):
            r = w * S / 2
            d.ellipse((x * S - r, y * S - r, x * S + r, y * S + r), fill=c + (255,))


def chat_glyph(d, col, w):
    # one speech bubble with three dots
    x0, y0, x1, y1 = CX - R * 0.6, CY - R * 0.42, CX + R * 0.6, CY + R * 0.3
    rad = (y1 - y0) / 2
    d.rounded_rectangle([x0 * S, y0 * S, x1 * S, y1 * S], radius=rad * S, outline=col[0] + (255,), width=w * S)
    tail = [(x0 + R * 0.2, y1 - 2), (x0 + R * 0.08, y1 + R * 0.32), (x0 + R * 0.44, y1 - 1)]
    d.line([(x * S, y * S) for x, y in tail], fill=col[0] + (255,), width=w * S, joint="curve")
    for i in (-1, 0, 1):
        x, y, r = CX + i * R * 0.27, (y0 + y1) / 2, w * 0.85
        d.ellipse(((x - r) * S, (y - r) * S, (x + r) * S, (y + r) * S), fill=col[1] + (255,))


def badge(glyph):
    out = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    # the disc
    disc = layer()
    ImageDraw.Draw(disc).ellipse([(CX - R) * S, (CY - R) * S, (CX + R) * S, (CY + R) * S], fill=(6, 12, 30, 255))
    out = Image.alpha_composite(out, down(disc))
    # the ring, glowing
    ring = layer()
    gradient_ring(ImageDraw.Draw(ring), 9)
    ring = down(ring)
    out = Image.alpha_composite(out, glow(ring, 16, 1.4))
    out = Image.alpha_composite(out, glow(ring, 6, 1.6))
    out = Image.alpha_composite(out, ring)
    # the glyph, glowing, with a white-hot core
    g = layer()
    glyph(ImageDraw.Draw(g), (CYAN, VIOLET), 15)
    g = down(g)
    out = Image.alpha_composite(out, glow(g, 12, 1.5))
    out = Image.alpha_composite(out, g)
    core = layer()
    glyph(ImageDraw.Draw(core), (WHITE, WHITE), 5)
    core = down(core)
    core.putalpha(core.getchannel("A").point(lambda v: int(v * 0.7)))
    return Image.alpha_composite(out, core)


for kind, glyph in (("studio", chat_glyph), ("code", code_glyph)):
    Image.alpha_composite(base, badge(glyph)).save(f"{OUT}/lexi-{kind}-1024.png")
