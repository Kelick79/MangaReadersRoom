import sys, math, os
from PIL import Image, ImageDraw, ImageFilter, ImageChops
OUT = sys.argv[1]
S = 1024

def lerp(a, b, t): return tuple(int(a[i] + (b[i]-a[i])*t) for i in range(len(a)))

def gradient(w, h, c1, c2, diag=True):
    g = Image.new("RGBA", (w, h))
    px = g.load()
    for y in range(h):
        for x in range(w):
            t = ((x + y) / (w + h)) if diag else y / h
            px[x, y] = lerp(c1, c2, t)
    return g

def rounded_mask(w, h, r):
    m = Image.new("L", (w, h), 0)
    ImageDraw.Draw(m).rounded_rectangle([0, 0, w-1, h-1], radius=r, fill=255)
    return m

def app_icon(detail=True):
    """Full-detail master at 1024px."""
    s = S
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    # background squircle with gradient
    bg = gradient(s, s, (58, 46, 140, 255), (22, 24, 58, 255))
    # soft glow top-left
    glow = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(glow).ellipse([-s*0.3, -s*0.35, s*0.8, s*0.6], fill=(140, 120, 255, 90))
    glow = glow.filter(ImageFilter.GaussianBlur(s*0.12))
    bg = Image.alpha_composite(bg, glow)
    img.paste(bg, (0, 0), rounded_mask(s, s, int(s*0.225)))

    # book geometry
    cx = s/2; top = s*0.25; bot = s*0.76; spread = s*0.355; sag = s*0.035
    lp = [(cx, top+sag), (cx-spread, top), (cx-spread, bot), (cx, bot+sag)]
    rp = [(cx, top+sag), (cx+spread, top), (cx+spread, bot), (cx, bot+sag)]
    # shadow
    sh = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(sh).polygon([(p[0], p[1]+s*0.03) for p in lp+rp[::-1]], fill=(0, 0, 0, 140))
    sh = sh.filter(ImageFilter.GaussianBlur(s*0.025))
    img = Image.alpha_composite(img, sh)
    d = ImageDraw.Draw(img)
    # page thickness (stack)
    for i in range(3, 0, -1):
        off = i * s*0.008
        d.polygon([(cx, bot+sag+off), (cx-spread+off*0.3, bot+off), (cx-spread+off*0.3, bot), (cx, bot+sag)], fill=(205, 196, 178, 255))
        d.polygon([(cx, bot+sag+off), (cx+spread-off*0.3, bot+off), (cx+spread-off*0.3, bot), (cx, bot+sag)], fill=(195, 186, 168, 255))
    d.polygon(lp, fill=(252, 249, 241, 255))
    d.polygon(rp, fill=(244, 238, 224, 255))
    # gutter shading
    gut = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(gut).rectangle([cx-s*0.03, top, cx+s*0.03, bot+sag], fill=(120, 100, 80, 70))
    gut = gut.filter(ImageFilter.GaussianBlur(s*0.012))
    pagemask = Image.new("L", (s, s), 0); ImageDraw.Draw(pagemask).polygon(lp+rp[::-1], fill=255)
    img = Image.composite(Image.alpha_composite(img, gut), img, pagemask)
    d = ImageDraw.Draw(img)
    ink = (40, 38, 52, 255)
    # right page: manga panels (reading starts on the right)
    m = s*0.035
    x0, x1 = cx + m, cx + spread - m
    y0, y1 = top + m + sag*0.6, bot - m
    w = max(2, int(s*(0.009 if detail else 0.02)))
    ymid = y0 + (y1-y0)*0.45
    d.rectangle([x0, y0, x1, ymid - m*0.4], outline=ink, width=w)
    xm = x0 + (x1-x0)*0.42
    d.rectangle([x0, ymid + m*0.4, xm - m*0.3, y1], outline=ink, width=w)
    d.rectangle([xm + m*0.3, ymid + m*0.4, x1, y1], outline=ink, width=w)
    # speed lines in top panel
    if detail:
        for i in range(7):
            yy = y0 + (ymid - y0) * (0.2 + i*0.1)
            d.line([(x0+m*0.6, yy), (x0 + (x1-x0)*0.55 - i*s*0.006, yy)], fill=(40, 38, 52, 120), width=max(1, w//2))
    if not detail:
        # small sizes: bold blocks instead of fine line art
        for i in range(4):
            yy = top + s*0.09 + i * s*0.1
            d.rounded_rectangle([cx - spread + m*1.1, yy, cx - m*1.1 - (s*0.08 if i == 3 else 0), yy + s*0.04], radius=s*0.02, fill=(120, 110, 100, 255))
        return finish(img, s, cx, spread, top)
    # speech bubble overlapping top panel
    bx, by, br = x0 + (x1-x0)*0.5, y0 + (ymid-y0)*0.5, s*0.075
    d.ellipse([bx-br*1.2, by-br, bx+br*1.2, by+br], fill=(255, 255, 255, 255), outline=ink, width=w)
    d.polygon([(bx-br*0.6, by+br*0.75), (bx-br*1.1, by+br*1.55), (bx-br*0.1, by+br*0.9)], fill=(255, 255, 255, 255))
    d.line([(bx-br*0.6, by+br*0.82), (bx-br*1.1, by+br*1.55), (bx-br*0.1, by+br*0.95)], fill=ink, width=w)
    for k in range(3):
        rr = s*0.011
        d.ellipse([bx-br*0.5+k*br*0.5-rr, by-rr, bx-br*0.5+k*br*0.5+rr, by+rr], fill=ink)
    return finish(img, s, cx, spread, top, lines=(cx, spread, m))

def finish(img, s, cx, spread, top, lines=None):
    d = ImageDraw.Draw(img)
    if lines:
        cx, spread, m = lines
        lx0, lx1 = cx - spread + m*1.1, cx - m*1.1
        for i in range(7):
            yy = top + s*0.075 + i * s*0.06
            ln = 1.0 if i % 3 != 2 else 0.65
            d.rounded_rectangle([lx0, yy, lx0 + (lx1-lx0)*ln, yy + s*0.016], radius=s*0.008, fill=(150, 140, 128, 255))
    rx = cx + spread - s*0.085
    rib = [(rx, top - s*0.035), (rx + s*0.055, top - s*0.035), (rx + s*0.055, top + s*0.2), (rx + s*0.0275, top + s*0.165), (rx, top + s*0.2)]
    rs = Image.new("RGBA", (s, s), (0, 0, 0, 0)); ImageDraw.Draw(rs).polygon([(p[0]+s*0.008, p[1]+s*0.01) for p in rib], fill=(0,0,0,90))
    img = Image.alpha_composite(img, rs.filter(ImageFilter.GaussianBlur(s*0.008)))
    d = ImageDraw.Draw(img)
    d.polygon(rib, fill=(240, 84, 92, 255))
    d.polygon(rib[:2] + [(rx + s*0.055, top - s*0.02), (rx, top - s*0.02)], fill=(255, 130, 130, 255))
    return img

def simple_icon():
    """Simplified glyph for 16-32 px: no speed lines, bolder."""
    return app_icon(detail=False)

def doc_icon(label, accent):
    s = S
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    x0, y0, x1, y1, fold = s*0.18, s*0.06, s*0.82, s*0.94, s*0.2
    body = [(x0, y0), (x1-fold, y0), (x1, y0+fold), (x1, y1), (x0, y1)]
    sh = Image.new("RGBA", (s, s), (0, 0, 0, 0)); ImageDraw.Draw(sh).polygon([(p[0]+s*0.015, p[1]+s*0.02) for p in body], fill=(0,0,0,110))
    img = Image.alpha_composite(img, sh.filter(ImageFilter.GaussianBlur(s*0.02))); d = ImageDraw.Draw(img)
    d.polygon(body, fill=(250, 248, 243, 255), outline=(170, 165, 155, 255))
    d.polygon([(x1-fold, y0), (x1-fold, y0+fold), (x1, y0+fold)], fill=(220, 214, 200, 255))
    # mini app glyph
    g = app_icon(detail=False).resize((int(s*0.42), int(s*0.42)), Image.LANCZOS)
    img.alpha_composite(g, (int(s/2 - s*0.21), int(s*0.24)))
    d = ImageDraw.Draw(img)
    # label band
    d.rounded_rectangle([x0 + s*0.05, s*0.72, x1 - s*0.05, s*0.86], radius=s*0.03, fill=accent)
    from PIL import ImageFont
    font = None
    for f in ["DejaVuSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]:
        try: font = ImageFont.truetype(f, int(s*0.1)); break
        except Exception: pass
    d.text((s/2, s*0.79), label, fill=(255, 255, 255, 255), font=font, anchor="mm")
    return img

def save_ico(master, path, small=None):
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    frames = []
    for n in sizes:
        src = small if (small is not None and n <= 32) else master
        frames.append(src.resize((n, n), Image.LANCZOS))
    frames[-1].save(path, format="ICO", sizes=[(n, n) for n in sizes], append_images=frames[:-1])

os.makedirs(f"{OUT}/icons", exist_ok=True)
os.makedirs(f"{OUT}/msix/Assets", exist_ok=True)
master = app_icon(); small = simple_icon()
master.save(f"{OUT}/icons/icon-1024.png")
master.resize((256, 256), Image.LANCZOS).save(f"{OUT}/icons/icon-256.png")
save_ico(master, f"{OUT}/icons/app.ico", small)
save_ico(doc_icon("CBZ", (88, 70, 190, 255)), f"{OUT}/icons/comic.ico")
save_ico(doc_icon("TXT", (60, 140, 120, 255)), f"{OUT}/icons/text.ico")
doc_icon("CBZ", (88, 70, 190, 255)).resize((256,256), Image.LANCZOS).save("/tmp/iconwork/doc_preview.png")

# MSIX assets: base + scale-200, unplated taskbar sizes
A = f"{OUT}/msix/Assets/"
for f in os.listdir(A): os.remove(A + f)
def put(name, w, h, src=master, pad=0.0):
    canvas = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    side = int(min(w, h) * (1 - pad))
    g = (small if side <= 32 else src).resize((side, side), Image.LANCZOS)
    canvas.alpha_composite(g, ((w - side)//2, (h - side)//2))
    canvas.save(A + name)
# Unqualified names only: scale/targetsize variants would need a resources.pri (MakePri).
put("Square44x44Logo.png", 44, 44)
put("Square150x150Logo.png", 150, 150, pad=0.2)
put("Wide310x150Logo.png", 310, 150, pad=0.2)
put("StoreLogo.png", 50, 50)
# preview sheet
sheet = Image.new("RGBA", (1100, 300), (240, 240, 240, 255))
x = 10
for n in (256, 128, 64, 48, 32, 24, 16):
    src = small if n <= 32 else master
    sheet.alpha_composite(src.resize((n, n), Image.LANCZOS), (x, 20)); x += n + 20
dark = Image.new("RGBA", (1100, 300), (32, 32, 32, 255)); sheet.alpha_composite(dark.crop((0,0,1100,0)) if False else Image.new("RGBA",(1,1)), (0,0))
sheet.save("/tmp/iconwork/sheet.png")
