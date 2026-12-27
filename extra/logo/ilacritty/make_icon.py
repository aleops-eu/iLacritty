import sys
from PIL import Image, ImageDraw, ImageFilter, ImageChops

S = 4
N = 1024 * S

def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))

def vgradient(w, h, top, bottom):
    g = Image.new("RGBA", (1, h))
    for y in range(h):
        g.putpixel((0, y), lerp(top, bottom, y / max(h - 1, 1)))
    return g.resize((w, h))

def dgradient(w, h, a, b):
    g = Image.new("RGBA", (w, h))
    px = g.load()
    for y in range(h):
        for x in range(0, w, 1):
            t = (x / w * 0.6 + y / h * 0.4)
            px[x, y] = lerp(a, b, t)
    return g

def rrect_mask(size, box, r):
    m = Image.new("L", size, 0)
    ImageDraw.Draw(m).rounded_rectangle(box, r, fill=255)
    return m

def s(v):
    return int(v * S)

img = Image.new("RGBA", (N, N), (0, 0, 0, 0))

x0, y0, x1, y1 = s(100), s(100), s(924), s(924)
radius = s(185)

shadow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
ImageDraw.Draw(shadow).rounded_rectangle((x0, y0 + s(14), x1, y1 + s(14)), radius, fill=(0, 0, 0, 120))
shadow = shadow.filter(ImageFilter.GaussianBlur(s(18)))
img.alpha_composite(shadow)

body_mask = rrect_mask((N, N), (x0, y0, x1, y1), radius)
body = Image.new("RGBA", (N, N), (0, 0, 0, 0))
bg = vgradient(x1 - x0, y1 - y0, (30, 36, 50, 255), (8, 10, 15, 255))
body.paste(bg, (x0, y0))

d = ImageDraw.Draw(body)
bar_h = s(150)
d.rectangle((x0, y0, x1, y0 + bar_h), fill=(22, 27, 38, 255))
for i, c in enumerate([(237, 106, 94), (245, 191, 79), (98, 197, 84)]):
    cx = x0 + s(78) + i * s(56)
    cy = y0 + bar_h // 2
    rr = s(18)
    d.ellipse((cx - rr, cy - rr, cx + rr, cy + rr), fill=c + (255,))
tab_x0 = x0 + s(270)
tab_w = s(230)
d.rounded_rectangle((tab_x0, y0 + s(28), tab_x0 + tab_w, y0 + bar_h + s(40)), s(26), fill=(14, 17, 24, 255))
d.rounded_rectangle((tab_x0 + s(48), y0 + s(68), tab_x0 + tab_w - s(48), y0 + s(90)), s(11), fill=(150, 156, 170, 255))
d.rounded_rectangle((tab_x0 + tab_w + s(40), y0 + s(68), tab_x0 + tab_w + s(170), y0 + s(90)), s(11), fill=(70, 78, 94, 255))
d.rectangle((x0, y0 + bar_h, x1, y1), fill=None)
body_area_top = y0 + bar_h
d.rectangle((x0, body_area_top, x1, y1), fill=None)
pane = vgradient(x1 - x0, y1 - body_area_top, (14, 17, 24, 255), (7, 9, 13, 255))
body.paste(pane, (x0, body_area_top))

d = ImageDraw.Draw(body)
div_x = x0 + s(530)
d.rectangle((div_x - s(3), body_area_top, div_x + s(3), y1), fill=(52, 60, 76, 255))

chev = Image.new("L", (N, N), 0)
cd = ImageDraw.Draw(chev)
w = s(62)
px0, py0 = x0 + s(120), body_area_top + s(170)
tip = (x0 + s(330), body_area_top + s(340))
py1 = body_area_top + s(510)
cd.line([(px0, py0), tip, (px0, py1)], fill=255, width=w, joint="curve")
for p in [(px0, py0), (px0, py1), tip]:
    cd.ellipse((p[0] - w // 2, p[1] - w // 2, p[0] + w // 2, p[1] + w // 2), fill=255)
grad = dgradient(N // 8, N // 8, (255, 196, 90, 255), (240, 113, 120, 255)).resize((N, N))
body.paste(grad, (0, 0), chev)

d = ImageDraw.Draw(body)
d.rounded_rectangle((x0 + s(372), body_area_top + s(470), x0 + s(470), body_area_top + s(530)), s(8), fill=(217, 215, 206, 255))

lines = [(190, (127, 217, 98)), (130, (90, 98, 114)), (170, (90, 98, 114)), (160, (83, 189, 250)), (110, (90, 98, 114))]
ly = body_area_top + s(150)
for length, col in lines:
    d.rounded_rectangle((div_x + s(56), ly, div_x + s(56) + s(length), ly + s(34)), s(17), fill=col + (255,))
    ly += s(86)

hl = Image.new("RGBA", (N, N), (0, 0, 0, 0))
ImageDraw.Draw(hl).rounded_rectangle((x0, y0, x1, y1), radius, outline=(255, 255, 255, 38), width=s(3))
body.alpha_composite(hl)

clipped = Image.new("RGBA", (N, N), (0, 0, 0, 0))
clipped.paste(body, (0, 0), body_mask)
img.alpha_composite(clipped)

out = img.resize((1024, 1024), Image.LANCZOS)
out.save(sys.argv[1])
