"""Generate an original, copyright-free demo library for screenshots.

Every cover and page is procedural placeholder art drawn here; titles are invented.
"""
import math, os, random, sys, zipfile, io
from PIL import Image, ImageDraw, ImageFont, ImageFilter
import numpy as np

OUT = sys.argv[1]
INTER_B = "/usr/share/fonts/opentype/inter/InterDisplay-Black.otf"
INTER_SB = "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf"
INTER_R = "/usr/share/fonts/opentype/inter/Inter-Medium.otf"
JP = "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf"
W, H = 1200, 1700


def font(p, s):
    return ImageFont.truetype(p, s)


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def gradient(w, h, top, bottom):
    t = np.linspace(0, 1, h)[:, None, None]
    a = np.array(top, float)[None, None, :]
    b = np.array(bottom, float)[None, None, :]
    arr = (a + (b - a) * t) * np.ones((1, w, 1))
    return Image.fromarray(arr.astype(np.uint8), "RGB")


def halftone(w, h, level, spacing=9):
    """Grey screentone: dots whose size follows `level` (0..1 array or float)."""
    img = Image.new("L", (w, h), 255)
    d = ImageDraw.Draw(img)
    for y in range(0, h + spacing, spacing):
        off = (y // spacing % 2) * spacing / 2
        for x in range(0, w + spacing, spacing):
            lv = level(x / w, y / h) if callable(level) else level
            r = spacing * 0.62 * math.sqrt(max(0, lv))
            if r > 0.4:
                d.ellipse([x + off - r, y - r, x + off + r, y + r], fill=0)
    return img


# ---------- covers ----------

def figure(d, cx, base, s, col, hair, rng):
    """A simple original character silhouette: head, hair, shoulders."""
    d.rounded_rectangle([cx - 1.1 * s, base - 1.6 * s, cx + 1.1 * s, base + 2 * s], radius=int(0.6 * s), fill=col)
    d.ellipse([cx - 0.55 * s, base - 2.75 * s, cx + 0.55 * s, base - 1.45 * s], fill=lerp(col, (255, 230, 210), 0.75))
    pts = [(cx - 0.65 * s, base - 2.05 * s), (cx - 0.6 * s, base - 2.9 * s), (cx, base - 3.1 * s),
           (cx + 0.62 * s, base - 2.85 * s), (cx + 0.7 * s, base - 1.8 * s), (cx + 0.35 * s, base - 2.45 * s),
           (cx - 0.2 * s, base - 2.55 * s)]
    d.polygon(pts, fill=hair)
    d.ellipse([cx - 0.28 * s, base - 2.2 * s, cx - 0.14 * s, base - 2.04 * s], fill=(30, 30, 40))
    d.ellipse([cx + 0.14 * s, base - 2.2 * s, cx + 0.28 * s, base - 2.04 * s], fill=(30, 30, 40))


def cover(title, jp, vol, pal, motif, seed):
    rng = random.Random(seed)
    top, bottom, accent, ink, hair = pal
    img = gradient(W, H, top, bottom)
    d = ImageDraw.Draw(img)
    # sky element
    mx, my, mr = rng.randint(250, 950), rng.randint(350, 650), rng.randint(140, 230)
    d.ellipse([mx - mr, my - mr, mx + mr, my + mr], fill=accent)
    if motif == "lanterns":
        for i in range(9):
            x = 80 + i * 130 + rng.randint(-20, 20)
            y = 260 + int(60 * math.sin(i * 0.8)) + rng.randint(0, 40)
            d.line([x, 0, x, y], fill=ink, width=3)
            d.rounded_rectangle([x - 34, y, x + 34, y + 90], radius=30, fill=(240, 120, 70))
            d.rectangle([x - 22, y - 6, x + 22, y + 4], fill=ink)
    elif motif == "stars":
        for _ in range(140):
            x, y, r = rng.randint(0, W), rng.randint(0, 1000), rng.choice([1, 1, 2, 3])
            d.ellipse([x - r, y - r, x + r, y + r], fill=(255, 250, 230))
    elif motif == "waves":
        for k in range(7):
            y0 = 1000 + k * 70
            pts = [(x, y0 + 26 * math.sin(x / 70 + k)) for x in range(0, W + 20, 20)]
            d.line(pts, fill=lerp(accent, (255, 255, 255), 0.4), width=8)
    elif motif == "kites":
        for _ in range(5):
            x, y, s = rng.randint(150, 1050), rng.randint(150, 700), rng.randint(40, 80)
            d.polygon([(x, y - s), (x + s * 0.7, y), (x, y + s * 1.2), (x - s * 0.7, y)], fill=lerp(accent, (255, 255, 255), rng.random() * 0.5))
            d.line([(x, y + s * 1.2)] + [(x + 15 * math.sin(t / 2), y + s * 1.2 + t * 12) for t in range(14)], fill=ink, width=3)
    elif motif == "pines":
        for _ in range(16):
            x, s = rng.randint(-50, W + 50), rng.randint(120, 300)
            b = 1150 + rng.randint(-60, 60)
            d.polygon([(x, b - s * 2), (x + s * 0.6, b), (x - s * 0.6, b)], fill=lerp(ink, bottom, rng.random() * 0.4))
    # skyline / ground
    x = 0
    while x < W:
        bw, bh = rng.randint(70, 170), rng.randint(180, 520)
        d.rectangle([x, 1250 - bh, x + bw, H], fill=lerp(ink, bottom, 0.25))
        for wy in range(1250 - bh + 30, 1250, 55):
            for wx in range(x + 18, x + bw - 20, 38):
                if rng.random() < 0.35:
                    d.rectangle([wx, wy, wx + 14, wy + 22], fill=lerp(accent, (255, 255, 255), 0.3))
        x += bw + rng.randint(4, 20)
    d.rectangle([0, 1250, W, H], fill=ink)
    figure(d, W // 2 + rng.randint(-120, 120), 1180, 150, lerp(accent, ink, 0.55), hair, rng)
    # title block on the dark ground
    tf = font(INTER_B, 118 if len(title) < 14 else 96 if len(title) < 18 else 80)
    tw = d.textlength(title.upper(), font=tf)
    d.rectangle([0, 1400, W, H], fill=ink)
    d.text(((W - tw) / 2, 1430), title.upper(), font=tf, fill=(250, 246, 238))
    jf = font(JP, 50)
    jw = d.textlength(jp, font=jf)
    d.text(((W - jw) / 2, 1570), jp, font=jf, fill=lerp((250, 246, 238), accent, 0.6))
    if vol:
        d.ellipse([W - 190, 60, W - 50, 200], fill=(250, 246, 238))
        vf = font(INTER_B, 80)
        vs = str(vol)
        vw = d.textlength(vs, font=vf)
        d.text((W - 120 - vw / 2, 82), vs, font=vf, fill=ink)
    d.text((50, H - 50), "KELICK DEMO ART", font=font(INTER_SB, 24), fill=lerp(ink, (250, 246, 238), 0.5))
    return img


# ---------- manga pages ----------

LINES_JP = ["今夜も\n灯りが\n消えた", "待って！", "どこへ\n行くの？", "風が\n変わった",
            "大丈夫、\nすぐ戻る", "……え？", "見て、\nあれ！", "約束だよ", "間に合う\nかな", "ふふっ"]


def vbubble(d, x, y, text, rng):
    """Speech bubble with vertical Japanese text, columns right to left."""
    cols = text.split("\n")
    f = font(JP, 34)
    rows = max(len(c) for c in cols)
    bw, bh = 46 * len(cols) + 50, 40 * rows + 60
    d.ellipse([x - bw / 2, y - bh / 2, x + bw / 2, y + bh / 2], fill=255, outline=0, width=4)
    d.polygon([(x - 10, y + bh / 2 - 8), (x + 14, y + bh / 2 - 6), (x + rng.choice([-50, 50]), y + bh / 2 + 40)], fill=255, outline=0)
    d.line([(x - 9, y + bh / 2 - 9), (x + 13, y + bh / 2 - 7)], fill=255, width=6)
    x0 = x + 46 * len(cols) / 2 - 40
    for ci, c in enumerate(cols):
        for ri, ch in enumerate(c):
            d.text((x0 - ci * 46, y - 40 * rows / 2 + ri * 40), ch, font=f, fill=0)


def panel_art(w, h, kind, rng):
    p = Image.new("L", (w, h), 255)
    d = ImageDraw.Draw(p)
    if kind == "sky":
        p.paste(halftone(w, h, lambda u, v: 0.55 * (1 - v)), (0, 0))
        d = ImageDraw.Draw(p)
        x = 0
        while x < w:
            bw, bh = rng.randint(40, 110), rng.randint(int(h * 0.2), int(h * 0.6))
            d.rectangle([x, h - bh, x + bw, h], fill=40, outline=0, width=3)
            for wy in range(h - bh + 20, h - 10, 34):
                for wx in range(x + 10, x + bw - 14, 26):
                    if rng.random() < 0.4:
                        d.rectangle([wx, wy, wx + 10, wy + 16], fill=230)
            x += bw + rng.randint(2, 10)
    elif kind == "speed":
        cx, cy = w * rng.uniform(0.3, 0.7), h * rng.uniform(0.3, 0.7)
        for i in range(160):
            a = rng.uniform(0, 2 * math.pi)
            r0 = rng.uniform(0.25, 0.45) * min(w, h)
            d.line([cx + r0 * math.cos(a), cy + r0 * math.sin(a), cx + 2 * max(w, h) * math.cos(a), cy + 2 * max(w, h) * math.sin(a)], fill=0, width=rng.choice([1, 2, 3]))
    elif kind == "face":
        p.paste(halftone(w, h, 0.18, 8), (0, 0))
        d = ImageDraw.Draw(p)
        s = min(w, h) * 0.32
        cx, cy = w * 0.64, h * 0.58
        d.rounded_rectangle([cx - 1.3 * s, cy + 0.6 * s, cx + 1.3 * s, cy + 3 * s], radius=int(s * 0.5), fill=255, outline=0, width=4)
        d.ellipse([cx - 0.75 * s, cy - 0.9 * s, cx + 0.75 * s, cy + 0.9 * s], fill=255, outline=0, width=4)
        hair = [(cx - 0.85 * s, cy + 0.1 * s), (cx - 0.8 * s, cy - 0.9 * s), (cx - 0.2 * s, cy - 1.15 * s), (cx + 0.6 * s, cy - 1.0 * s),
                (cx + 0.9 * s, cy + 0.3 * s), (cx + 0.5 * s, cy - 0.4 * s), (cx + 0.1 * s, cy - 0.55 * s), (cx - 0.4 * s, cy - 0.35 * s)]
        d.polygon(hair, fill=20, outline=0)
        for ex in (-0.32, 0.32):
            d.ellipse([cx + (ex - 0.13) * s, cy - 0.05 * s, cx + (ex + 0.13) * s, cy + 0.28 * s], fill=0)
            d.ellipse([cx + (ex - 0.05) * s, cy + 0.02 * s, cx + (ex + 0.03) * s, cy + 0.1 * s], fill=255)
        d.arc([cx - 0.2 * s, cy + 0.4 * s, cx + 0.2 * s, cy + 0.6 * s], 20, 160, fill=0, width=3)
    elif kind == "lantern":
        p.paste(halftone(w, h, lambda u, v: 0.7 - 0.5 * math.hypot(u - 0.5, v - 0.5) * 2, 10), (0, 0))
        d = ImageDraw.Draw(p)
        for i in range(rng.randint(2, 4)):
            x, y = w * (0.2 + 0.25 * i), h * rng.uniform(0.3, 0.55)
            d.line([x, 0, x, y], fill=0, width=3)
            d.rounded_rectangle([x - 30, y, x + 30, y + 80], radius=26, fill=250, outline=0, width=4)
            for k in range(1, 4):
                d.line([x - 28, y + k * 20, x + 28, y + k * 20], fill=0, width=2)
    elif kind == "street":
        vy = h * 0.4
        for i in range(-6, 7):
            d.line([w / 2, vy, w / 2 + i * w / 3, h], fill=0, width=2)
        d.rectangle([0, 0, w, vy], fill=255)
        p.paste(halftone(w, int(vy), 0.3, 10), (0, 0))
        d = ImageDraw.Draw(p)
        d.line([0, vy, w, vy], fill=0, width=3)
        for side in (-1, 1):
            for k in range(5):
                x = w / 2 + side * (60 + k * k * 18)
                d.line([x, vy - 40 - k * 30, x, vy + 20 + k * 40], fill=0, width=3 + k)
    return p


def manga_page(seed, title, n):
    rng = random.Random(seed)
    img = Image.new("L", (W, H), 255)
    d = ImageDraw.Draw(img)
    m, g = 70, 22
    rows = rng.choice([[1, 2, 2], [2, 1, 2], [1, 2, 1, 2], [2, 2, 1], [1, 1, 2]])
    hs = [rng.uniform(0.8, 1.3) for _ in rows]
    tot = sum(hs)
    y = m
    avail = H - 2 * m - 60 - g * (len(rows) - 1)
    for r, hh in zip(rows, hs):
        ph = int(avail * hh / tot)
        split = rng.uniform(0.35, 0.65)
        xs = [m, W - m] if r == 1 else [m, int(m + (W - 2 * m) * split) - g // 2, int(m + (W - 2 * m) * split) + g // 2, W - m]
        for i in range(0, len(xs), 2):
            x0, x1 = xs[i], xs[i + 1]
            kind = rng.choice(["sky", "speed", "face", "face", "lantern", "street"])
            art = panel_art(x1 - x0, ph, kind, rng)
            img.paste(art, (x0, y))
            d.rectangle([x0, y, x1, y + ph], outline=0, width=6)
            if kind in ("face", "street", "lantern") and rng.random() < 0.8:
                vbubble(d, x0 + (x1 - x0) * (0.22 if kind == "face" else rng.uniform(0.25, 0.75)), y + ph * rng.uniform(0.3, 0.45), rng.choice(LINES_JP), rng)
        y += ph + g
    f = font(INTER_R, 26)
    d.text((W / 2 - 20, H - 70), str(n), font=f, fill=0)
    return img.convert("RGB")


def wide_spread(seed):
    rng = random.Random(seed)
    img = Image.new("L", (W * 2, H), 255)
    art = panel_art(W * 2 - 140, H - 140, "sky", rng)
    img.paste(art, (70, 70))
    d = ImageDraw.Draw(img)
    d.rectangle([70, 70, W * 2 - 70, H - 70], outline=0, width=6)
    vbubble(d, W * 1.5, 420, "ここが\nランタン\n通り", rng)
    return img.convert("RGB")


SERIES = [
    ("Lantern Street", "ランタン通り", ((40, 52, 92), (196, 110, 88), (255, 214, 140), (24, 24, 36), (60, 30, 40)), "lanterns", 4, "folder"),
    ("Paper Moon Courier", "紙の月の配達人", ((18, 26, 54), (70, 90, 150), (246, 236, 200), (12, 14, 30), (240, 200, 90)), "stars", 3, "cbz"),
    ("Tidepool Detective", "潮だまり探偵", ((120, 196, 210), (24, 86, 120), (255, 240, 180), (10, 40, 60), (30, 30, 30)), "waves", 2, "pdf"),
    ("Kite and Compass", "凧と羅針盤", ((250, 214, 160), (230, 120, 90), (255, 250, 236), (60, 30, 40), (120, 50, 40)), "kites", 2, "folder"),
    ("Hollow Pine Diaries", "うつろ松日記", ((190, 214, 190), (60, 100, 80), (250, 246, 220), (20, 40, 30), (90, 60, 40)), "pines", 3, "zip"),
    ("Saltwind Bakery", "潮風ベーカリー", ((250, 230, 200), (220, 160, 120), (255, 255, 240), (70, 40, 30), (200, 120, 60)), "waves", 5, "folder"),
    ("Night Train Orchestra", "夜行列車楽団", ((10, 10, 30), (90, 40, 90), (240, 190, 120), (8, 8, 20), (30, 30, 60)), "stars", 2, "cbz"),
    ("Moss and Iron", "苔と鉄", ((170, 180, 150), (70, 80, 60), (230, 220, 170), (30, 30, 25), (40, 40, 40)), "pines", 6, "folder"),
    ("The Quiet Rooftop", "静かな屋上", ((140, 180, 230), (240, 200, 210), (255, 250, 250), (50, 50, 80), (70, 40, 30)), "kites", 1, "folder"),
    ("Firefly Archive", "蛍の書庫", ((20, 40, 30), (40, 70, 50), (220, 240, 120), (10, 20, 15), (60, 40, 30)), "stars", 3, "zip"),
    ("Red Umbrella Club", "赤い傘クラブ", ((90, 90, 110), (170, 170, 185), (220, 60, 60), (30, 30, 40), (20, 20, 20)), "lanterns", 2, "folder"),
    ("Summer of Small Gods", "小さな神々の夏", ((120, 200, 240), (250, 230, 150), (255, 255, 255), (40, 70, 60), (90, 50, 30)), "kites", 4, "cbz"),
]


def save_book(kind, path, pages):
    if kind == "folder":
        os.makedirs(path, exist_ok=True)
        for i, p in enumerate(pages):
            p.save(os.path.join(path, f"{i + 1:03d}.jpg"), quality=88)
    elif kind in ("cbz", "zip"):
        with zipfile.ZipFile(path, "w") as z:
            for i, p in enumerate(pages):
                b = io.BytesIO()
                p.save(b, "JPEG", quality=88)
                z.writestr(f"{i + 1:03d}.jpg", b.getvalue())
    elif kind == "pdf":
        pages[0].save(path, "PDF", save_all=True, append_images=pages[1:], resolution=150, quality=88)


def main():
    lib = os.path.join(OUT, "Manga")
    for si, (title, jp, pal, motif, vols, kind) in enumerate(SERIES):
        sd = os.path.join(lib, title)
        os.makedirs(sd, exist_ok=True)
        for v in range(1, vols + 1):
            pages = [cover(title, jp, v, pal, motif, si * 100 + v)]
            n = 14 if si == 0 else 8 if si < 5 else 3
            for k in range(n):
                pages.append(manga_page(si * 1000 + v * 50 + k, title, k + 2))
                if si == 0 and v == 1 and k == 5:
                    pages.append(wide_spread(7))
            name = f"{title} v{v:02d}"
            ext = {"folder": "", "cbz": ".cbz", "zip": ".zip", "pdf": ".pdf"}[kind]
            save_book(kind, os.path.join(sd, name + ext), pages)
    print("ok")


if __name__ == "__main__":
    main()
