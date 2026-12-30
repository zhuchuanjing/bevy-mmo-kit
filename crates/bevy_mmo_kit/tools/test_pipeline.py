"""用内存数据核对工具边界，测试不需要游戏资源。"""
from pathlib import Path
import struct
import tempfile
import unittest

import numpy as np

from . import bc, blocking, ktx2, texture, transcode, wasm_size


class Pipeline(unittest.TestCase):
    def test_array_binding_survives_transcoding(self):
        # 不同层使用不同颜色的 ASTC 常量块。边长非 4 的倍数，尾部 mip 仍占一个块。
        red = bytes.fromhex("fcfdffffffffffffffff00000000ffff")
        green = bytes.fromhex("fcfdffffffffffff0000ffff0000ffff")
        with tempfile.TemporaryDirectory() as folder:
            src = Path(folder) / "input.ktx2"
            dst = Path(folder) / "output.ktx2"
            for count in (0, 1, 2):
                with self.subTest(count=count):
                    layers = max(count, 1)
                    blocks = [red, green][:layers]
                    mips = [b"".join(block * n for block in blocks) for n in (4, 1, 1)]
                    texture.write_ktx(src, 7, 5, layers, mips, array=count == 1)
                    transcode.convert(src, dst, bc.FORMATS["bc7"])
                    for path, vk, model in ((src, 158, 162), (dst, 146, 134)):
                        header = bc.read_ktx2(path)
                        data = header["data"]
                        self.assertEqual((header["layers"], header["layer_count"]), (layers, count))
                        self.assertEqual(ktx2.layer_count(path), count)
                        self.assertEqual(struct.unpack_from("<I", data, 32)[0], count)
                        self.assertEqual((header["vk"], data[80 + 24 * 3 + 12]), (vk, model))
                        end = len(data)
                        for mip, (start, size, raw) in zip(mips, header["index"], strict=True):
                            self.assertEqual((start + size, size, raw, start % 16), (end, len(mip), len(mip), 0))
                            end = start
                    decoded = bc.decode_bc7(data[-64 * layers:], 8, 8 * layers)
                    self.assertEqual(list(decoded[::8, 0, :3].argmax(axis=1)), list(range(layers)))

    def test_invalid_array_keeps_previous_file(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "view.ktx2"
            path.write_bytes(b"previous")
            with self.assertRaises(ValueError):
                texture.write_ktx(path, 4, 4, 0, [], array=True)
            self.assertEqual(path.read_bytes(), b"previous")
            with self.assertRaises(ValueError):
                ktx2.layer_count(path)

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
