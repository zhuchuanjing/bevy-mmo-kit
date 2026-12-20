"""用内存数据核对工具边界，测试不需要游戏资源。"""
from pathlib import Path
import tempfile
import unittest

import numpy as np

from . import bc, blocking, texture, wasm_size


class Pipeline(unittest.TestCase):
    def test_unaligned_mips_and_layers(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "layers.ktx2"
            blocks = [bytes([n]) * length for n, length in enumerate([128, 32, 32])]
            texture.write_ktx(path, 7, 5, 2, blocks)
            header = bc.read_ktx2(path)
            self.assertEqual((header["width"], header["height"], header["layers"]), (7, 5, 2))
            self.assertEqual(header["vk"], texture.ASTC_4X4_SRGB)
            for idx, (offset, size, _) in enumerate(header["index"]):
                self.assertEqual(header["data"][offset:offset+size], blocks[idx])
                self.assertEqual(offset % 16, 0)

    def test_triangle_heights_and_bounds(self):
        data = np.array([[0, 1], [2, 5]], dtype=np.float32)
        inside, _, floor = blocking.terrain(None, (4, 4), None, heights=(data, [1, 1], [0, 0]))
        self.assertEqual(inside.sum(), 4)
        self.assertEqual(floor[0, 0], 0.75)
        self.assertEqual(floor[1, 1], 3.25)

    def test_wasm_policy_supplied_by_caller(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "empty.wasm"
            path.write_bytes(b"\0asm\1\0\0\0")
            self.assertEqual(wasm_size.report(path)["header"], 8)
            with self.assertRaises(ValueError):
                wasm_size.report(path, forbidden=(b"asm",))
