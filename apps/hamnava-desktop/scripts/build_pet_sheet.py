"""Build public/pet/states.png. Requires Python + Pillow (pip install Pillow).

Run: python apps/hamnava-desktop/scripts/build_pet_sheet.py
Original JPEGs are never modified. Transparent, aligned previews go in
art/pet-frames/processed/. Cells are 192px; order matches PET_POSES in petPose.ts.
"""
from collections import deque
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
CELL = 192
# Measured head centre, chin baseline, and scale for these source images.
# Align faces rather than full bounds so detached hands don't shrink the head.
POSES = {
    "idle": (1024, 1586, 0.116, 100),
    "listening": (605, 846, 0.18, 110),
    "thinking": (475, 747, 140 / 742, 100),
    "working": (625, 991, 140 / 950, 100),
    "speaking": (584, 1025, 140 / 946, 100),
}


def remove_background(image):
    """Remove only near-black pixels connected to the image boundary.

    The tolerance absorbs JPEG noise while preserving purple outlines and
    enclosed black details. Four-connected fill keeps pixel-art corners sharp.
    """
    result = image.convert("RGBA")
    width, height = result.size
    pixels = result.load()
    seen = bytearray(width * height)
    queue = deque()

    def visit(x, y):
        index = y * width + x
        if not seen[index]:
            seen[index] = 1
            if max(pixels[x, y][:3]) <= 18:
                pixels[x, y] = (0, 0, 0, 0)
                queue.append((x, y))

    for x in range(width):
        visit(x, 0)
        visit(x, height - 1)
    for y in range(height):
        visit(0, y)
        visit(width - 1, y)
    while queue:
        x, y = queue.popleft()
        for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
            if 0 <= nx < width and 0 <= ny < height:
                visit(nx, ny)
    return result


def build():
    source = ROOT / "art/pet-frames"
    processed = source / "processed"
    processed.mkdir(exist_ok=True)
    cells = []
    for name, (centre, chin, scale, target_x) in POSES.items():
        filename = "idle1.jpeg" if name == "idle" else f"{name}.jpeg"
        with Image.open(source / filename) as original:
            transparent = remove_background(original)
        resized = transparent.resize(
            (round(transparent.width * scale), round(transparent.height * scale)),
            Image.Resampling.NEAREST,
        )
        cell = Image.new("RGBA", (CELL, CELL))
        cell.alpha_composite(resized, (round(target_x - centre * scale), round(150 - chin * scale)))
        cell.save(processed / f"{name}.png", optimize=True)
        if name == "idle":
            cell.save(ROOT / "public/pet/idle.png", optimize=True)
        cells.append(cell)
    sheet = Image.new("RGBA", (CELL * len(cells), CELL))
    for index, cell in enumerate(cells):
        sheet.alpha_composite(cell, (index * CELL, 0))
    sheet.save(ROOT / "public/pet/states.png", optimize=True)


if __name__ == "__main__":
    build()
