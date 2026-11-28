"""Generate a deterministic photographic scan regression fixture.

The text, paper, table and camera transform are authored here. No third-party
photo or document is copied. Run with Pillow + NumPy; no network is required.
"""
from pathlib import Path
import json
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = Path(__file__).parent
FONT = Path("/usr/share/fonts/truetype/dejavu")
W, H = 600, 780
PHOTO_W, PHOTO_H = 1100, 850
CORNERS = np.array([[218, 67], [881, 126], [839, 795], [137, 715]], dtype=float)


def font(size, bold=False):
    return ImageFont.truetype(str(FONT / ("DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf")), size)


paper = Image.new("RGB", (W, H), (251, 250, 247))
draw = ImageDraw.Draw(paper)
draw.rectangle((42, 38, 49, 85), fill=(35, 90, 172))
draw.text((64, 37), "PDF STUDIO", font=font(25, True), fill=(32, 49, 69))
draw.text((65, 70), "DOCUMENT CAPTURE / QUALITY FIXTURE", font=font(10), fill=(88, 98, 108))
draw.line((42, 107, 558, 107), fill=(188, 195, 200), width=1)
draw.text((42, 132), "Quarterly project brief", font=font(26, True), fill=(29, 38, 47))
draw.text((42, 176), "Reference PS-2026-011  |  28 November 2026", font=font(12), fill=(96, 105, 114))
draw.text((42, 214), "A reliable workflow for everyday documents", font=font(17, True), fill=(33, 48, 64))
lines = [
    "Import images, capture a page with your camera, and arrange",
    "your document. Correct the perspective before applying",
    "image adjustments. Keep the original image so that every",
    "editing decision can be changed without losing quality.",
]
for i, line in enumerate(lines):
    draw.text((42, 247 + i * 22), line, font=font(14), fill=(43, 47, 52))
draw.text((42, 359), "CAPTURE REVIEW", font=font(12, True), fill=(35, 90, 172))
for i, text in enumerate(["All four page corners are visible", "Small text remains legible", "Shadows are reduced without erasing ink"]):
    y = 391 + i * 30
    draw.rectangle((43, y + 1, 55, y + 13), outline=(90, 103, 116), width=1)
    draw.text((69, y - 2), text, font=font(14), fill=(43, 47, 52))
table_y = 510
draw.rectangle((42, table_y, 558, table_y + 31), fill=(225, 234, 245))
for x, text in [(54, "Processing stage"), (343, "Status"), (452, "Result")]:
    draw.text((x, table_y + 8), text, font=font(12, True), fill=(33, 48, 64))
for i, row in enumerate([("Perspective correction", "Ready", "4 corners"), ("Lighting normalization", "Ready", "Local gain"), ("PDF export", "Ready", "A4 / 300 dpi")]):
    y = table_y + 32 + i * 34
    for x, text in zip([54, 343, 452], row):
        draw.text((x, y + 8), text, font=font(11), fill=(52, 57, 63))
    draw.line((42, y + 33, 558, y + 33), fill=(204, 210, 215), width=1)
draw.text((42, 681), "Fine-print check: 0123456789  ABC xyz  + - / %", font=font(10), fill=(117, 123, 130))
draw.line((42, 715, 558, 715), fill=(190, 197, 203), width=1)
draw.text((42, 732), "Synthetic camera fixture - no personal information", font=font(10), fill=(108, 117, 126))
draw.text((533, 731), "1", font=font(12), fill=(108, 117, 126))
paper.save(HERE / "scan-reference.png", optimize=True)

# A directional lighting field and mild warm cast are applied to the real text,
# rather than covering it with a translucent painted shadow after projection.
yy, xx = np.mgrid[:H, :W]
shade = 0.70 + 0.28 * xx / (W - 1) - 0.055 * np.exp(-((xx - W * 0.12) / (W * 0.16)) ** 2) * yy / H
lit = np.asarray(paper, dtype=float) * shade[..., None] * np.array([1.015, 1.0, 0.985])
lit = Image.fromarray(np.uint8(np.clip(lit, 0, 255))).convert("RGBA")

# Solve destination-photo → source-paper perspective coefficients, matching
# Pillow's inverse sampler and the production core's inverse-mapping design.
source = np.array([[0, 0], [W - 1, 0], [W - 1, H - 1], [0, H - 1]], dtype=float)
matrix, rhs = [], []
for (x, y), (u, v) in zip(CORNERS, source):
    matrix += [[x, y, 1, 0, 0, 0, -x * u, -y * u], [0, 0, 0, x, y, 1, -x * v, -y * v]]
    rhs += [u, v]
coefficients = np.linalg.solve(np.asarray(matrix), np.asarray(rhs))
page = lit.transform((PHOTO_W, PHOTO_H), Image.Transform.PERSPECTIVE, coefficients, Image.Resampling.BICUBIC, fillcolor=(0, 0, 0, 0))

rng = np.random.default_rng(20261128)
y, x = np.mgrid[:PHOTO_H, :PHOTO_W]
grain = rng.normal(0, 1.2, size=(PHOTO_H, PHOTO_W))
desk = 49 + 10 * x / PHOTO_W + 2.5 * np.sin(y / 8.5) + grain
rgb = np.stack([desk * 0.93, desk, desk * 1.07], axis=2)
background = Image.fromarray(np.uint8(np.clip(rgb, 0, 255))).convert("RGBA")
shadow = Image.new("L", (PHOTO_W, PHOTO_H), 0)
ImageDraw.Draw(shadow).polygon([tuple(p + (14, 16)) for p in CORNERS], fill=125)
shadow = shadow.filter(ImageFilter.GaussianBlur(13))
background.alpha_composite(Image.merge("RGBA", (Image.new("L", shadow.size),) * 3 + (shadow,)))
background.alpha_composite(page)
background.convert("RGB").save(HERE / "scan-photo.png", optimize=True)

expected = {
    "description": "Authored text document photographed with perspective, lighting gradient, warm cast, desk texture, and a cast shadow.",
    "width": PHOTO_W,
    "height": PHOTO_H,
    "corners": [{"x": float(x), "y": float(y)} for x, y in CORNERS],
    "normalized_corners": [{"x": float(x / (PHOTO_W - 1)), "y": float(y / (PHOTO_H - 1))} for x, y in CORNERS],
    "expected_text": ["PDF STUDIO", "Quarterly project brief", "Reference PS-2026-011", "Perspective correction"],
    "automated_corner_tolerance_pixels": 10,
    "license": "MIT; all visual content authored for PdfStudio",
}
(HERE / "scan-photo.expected.json").write_text(json.dumps(expected, indent=2) + "\n")
