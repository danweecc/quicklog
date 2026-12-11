"""Draws QuickLog's icon: app/assets/quicklog.png (1024px, for the Mac .icns), quicklog-256.png
(window icon) and quicklog.ico (16-256px).

Run once after changing the design: python app/assets/make_icon.py  (needs Pillow).
The outputs are committed, so builds don't need Python.
"""
from pathlib import Path
from PIL import Image, ImageDraw

HERE = Path(__file__).parent
S = 1024  # drawn at 4x then scaled down for smooth edges
BIG = S * 4


def draw() -> Image.Image:
    im = Image.new("RGBA", (BIG, BIG), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    m = BIG * 0.06
    d.rounded_rectangle([m, m, BIG - m, BIG - m], radius=BIG * 0.2, fill=(0x2F, 0x7D, 0xF6, 255))
    white = (255, 255, 255, 255)
    cx, top = BIG / 2, BIG * 0.30
    w = BIG * 0.045
    # Waves on both sides of the mast tip.
    for i, r in enumerate((0.13, 0.22, 0.31)):
        rr = BIG * r
        box = [cx - rr, top - rr, cx + rr, top + rr]
        alpha = 255 - i * 55
        col = (255, 255, 255, alpha)
        d.arc(box, start=-40, end=40, fill=col, width=int(w))
        d.arc(box, start=140, end=220, fill=col, width=int(w))
    # Mast: a tall thin triangle with a ball on top.
    base = BIG * 0.80
    d.polygon([(cx - BIG * 0.11, base), (cx + BIG * 0.11, base), (cx + w / 2, top), (cx - w / 2, top)], fill=white)
    # Cut the triangle into a lattice look with two cross bars in the background colour.
    blue = (0x2F, 0x7D, 0xF6, 255)
    for y in (0.50, 0.65):
        yy = BIG * y
        d.rectangle([cx - BIG * 0.12, yy - w * 0.35, cx + BIG * 0.12, yy + w * 0.35], fill=blue)
    br = BIG * 0.045
    d.ellipse([cx - br, top - br, cx + br, top + br], fill=white)
    return im.resize((S, S), Image.LANCZOS)


if __name__ == "__main__":
    img = draw()
    img.save(HERE / "quicklog.png")
    img.resize((256, 256), Image.LANCZOS).save(HERE / "quicklog-256.png")  # window icon, embedded in the exe
    img.save(HERE / "quicklog.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    print("wrote", HERE / "quicklog.png", HERE / "quicklog.ico")
