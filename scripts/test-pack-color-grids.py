"""Exercise both grid packers with synthetic PNGs generated in this test."""
from pathlib import Path
import tempfile
import unittest

import numpy as np
from PIL import Image

import pack_temperature_tint as temperature
import pack_vibrance_modern as vibrance


class GridExports(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        (self.root / 'g33').mkdir()

    def save(self, image):
        for name in ('0_0_25_0.png', '25_0_0_0.png'):
            image.save(self.root / 'g33' / name)

    def test_rejects_padded_and_transposed_grids(self):
        for size in [(1090, 33), (33, 1089)]:
            self.save(Image.new('RGB', size))
            for pack, args in [(vibrance.table, (25, 0)), (temperature.table, (25, 0, 33))]:
                with self.subTest(size=size, packer=pack.__module__):
                    with self.assertRaisesRegex(ValueError, r'\.png.*1089x33'):
                        pack(self.root, *args)

    def test_identity_grid_keeps_cube_order(self):
        cube = vibrance.identity()
        pixels = cube.transpose(2, 1, 0, 3).reshape(33, 1089, 3).astype(np.uint8)
        self.save(Image.fromarray(pixels))
        np.testing.assert_array_equal(vibrance.table(self.root, 25, 0), cube)
        encoded = temperature.table(self.root, 25, 0, 33)
        deltas = np.frombuffer(encoded, dtype=np.uint8).reshape(cube.shape)
        np.testing.assert_array_equal(deltas.cumsum(axis=2, dtype=np.uint8), cube)


if __name__ == '__main__':
    unittest.main()
