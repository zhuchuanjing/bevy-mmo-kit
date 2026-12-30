"""静态碰撞页的索引、机关移除、边界与缓存校验。"""
from hashlib import sha256
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest

from . import collision_pages as pages


class CollisionPages(unittest.TestCase):
    def test_exact_bucket_boundaries_and_removal(self):
        wall = struct.pack("<9f", 63.5, 0, -64, 64.5, 0, -64, 64, 1, -64)
        bridge = struct.pack("<If", 8, -0.0) + wall
        # 两个相邻支撑格跨过 64 米边界。负 Z 恰好 -64 的墙面桶属于前一页。
        rows = b"".join(struct.pack("<If", i, 1.25) + wall for i in [127, 128])
        index, proof, blocks = pages.build(wall * 2, rows + bridge, (256, 256), (wall, bridge))
        self.assertEqual(proof[8:], sha256(bridge).digest() + sha256(index).digest())
        self.assertEqual(index[16:48], sha256(wall).digest())
        keys = set()
        for x, y, size, digest in pages.ENTRY.iter_unpack(index[48:]):
            keys.add((x, y))
            body = blocks[digest.hex() + ".bin"]
            self.assertEqual((sha256(body).digest(), len(body)), (digest, size))
            magic, u, v, wl, sl = struct.unpack_from("<8sHHII", body)
            self.assertEqual((magic, u, v), (pages.BODY, x, y))
            self.assertEqual(pages.HEADER.unpack_from(body, 20)[3], int(y == 0))
            if y == 0:
                self.assertEqual(body[20 + 48 + 12:20 + wl], wall)
            self.assertEqual(pages.geom.HEADER.unpack_from(body, 20 + wl)[1], int(x == 0))
            if x == 0:
                tile = 20 + wl + sl
                slot = 7 if y == 0 else 0
                self.assertEqual(pages.TILE.unpack_from(body, tile), (0, -16 - y, 1 << slot, 1))
                self.assertEqual(pages.SPAN.unpack_from(body, tile + 13), (60, slot, 1, 0))
        self.assertEqual(keys, {(0, 0), (0, 1), (1, 0)})
        with self.assertRaises(ValueError):
            pages.build(wall, bridge, (256, 256), (b"", struct.pack("<If", 8, 0.0) + wall))
        with self.assertRaises(ValueError):
            pages.build(wall, rows + rows, (256, 256))

    def test_odd_stride_rle_and_missing_cache(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / "walls.bin").write_bytes(b"")
            rows = b"".join(struct.pack("<If36s", i, 0.0, b"") for i in range(18))
            (path / "surfaces.bin").write_bytes(rows)
            args = (path, path / "cache", path / "cells", (2, 9))
            w, s, files = pages.packed_pages(*args)
            self.assertEqual(len(files), 1)
            page, = files.values()
            expected = page.read_bytes()
            # 宽高非八的倍数时，跨行的单段仍须拆入不同格位。
            _, _, _, wal, support = struct.unpack_from("<8sHHII", expected)
            first = 20 + wal + support
            self.assertEqual(pages.TILE.unpack_from(expected, first), (0, -2, 0x101, 2))
            self.assertEqual(pages.TILE.unpack_from(expected, first + 27), (0, -1, 65535, 2))
            page.write_bytes(bytes(len(expected)))
            self.assertEqual(pages.packed_pages(*args), (w, s, files))
            self.assertEqual(page.read_bytes(), expected)
            page.unlink()
            self.assertEqual(pages.packed_pages(*args), (w, s, files))
            self.assertEqual(page.read_bytes(), expected)
            self.assertEqual(pages.packed_pages(*args), (w, s, files))

    def test_empty_area_omits_pages(self):
        w, s, files = pages.build(b"", b"", (256, 256))
        self.assertEqual((len(w), len(s), len(files)), (48, 72, 0))
