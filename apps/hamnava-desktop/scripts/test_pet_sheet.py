"""Run with: python -m unittest discover -s scripts -p 'test_pet_sheet.py'."""
import unittest
from PIL import Image
from build_pet_sheet import ROOT, CELL, remove_background


class BackgroundTests(unittest.TestCase):
    def test_new_idle_is_transparent_and_matches_sheet_and_fallback(self):
        with Image.open(ROOT / "art/pet-frames/processed/idle.png") as processed:
            idle = processed.convert("RGBA")
        with Image.open(ROOT / "public/pet/idle.png") as fallback:
            self.assertEqual(idle.tobytes(), fallback.convert("RGBA").tobytes())
        with Image.open(ROOT / "public/pet/states.png") as sheet:
            self.assertEqual(idle.tobytes(), sheet.crop((0, 0, CELL, CELL)).tobytes())
        self.assertEqual(idle.size, (CELL, CELL))
        self.assertEqual(idle.getpixel((0, 0))[3], 0)
        self.assertGreater(idle.getpixel((100, 100))[3], 0)
        self.assertGreater(idle.getbbox()[2] - idle.getbbox()[0], 120)

    def test_removes_border_black_but_preserves_enclosed_dark_pixels(self):
        image = Image.new("RGB", (7, 7), (3, 3, 3))
        for y in range(1, 6):
            for x in range(1, 6):
                image.putpixel((x, y), (30, 20, 50))
        image.putpixel((3, 3), (0, 0, 0))
        result = remove_background(image)
        self.assertEqual(result.getpixel((0, 0)), (0, 0, 0, 0))
        self.assertEqual(result.getpixel((1, 1)), (30, 20, 50, 255))
        self.assertEqual(result.getpixel((3, 3)), (0, 0, 0, 255))
        self.assertEqual(image.mode, "RGB")

    def test_flood_reaches_gaps_between_detached_hands_and_head(self):
        image = Image.new("RGB", (7, 7), (0, 0, 0))
        image.putpixel((2, 2), (200, 100, 50))
        image.putpixel((4, 4), (200, 100, 50))
        result = remove_background(image)
        self.assertEqual(result.getpixel((3, 3))[3], 0)
        self.assertEqual(result.getpixel((2, 2))[3], 255)
        self.assertEqual(result.getpixel((4, 4))[3], 255)
