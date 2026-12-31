"""缓存命中须保留产物位模式，恢复缺失页不应触碰其他页。"""
from hashlib import sha256
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from . import _cache, grid_pages


class PackedFiles(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def test_stamp_checks_all_chunks_without_reading_whole_target(self):
        target, stamp = self.root / "mesh.bin", self.root / "stamp"
        raw = bytes(range(256)) * 4096 + b"tail"
        _cache.store(target, stamp, raw)
        self.assertEqual(stamp.read_bytes(), sha256(raw).digest())
        read = Path.read_bytes
        def read_stamp(path):
            self.assertEqual(path, stamp)
            return read(path)
        with patch.object(Path, "read_bytes", read_stamp):
            self.assertTrue(_cache.valid(target, stamp))
        target.write_bytes(raw[:-1] + b"x")
        self.assertFalse(_cache.valid(target, stamp))
        stamp.unlink()
        self.assertFalse(_cache.valid(target, stamp))

    def test_interrupted_replace_keeps_old_file_and_cleans_temp(self):
        target = self.root / "track.bin"
        target.write_bytes(b"old")
        with patch.object(_cache.os, "replace", side_effect=OSError("interrupted")):
            with self.assertRaises(OSError):
                _cache.write(target, b"new")
        self.assertEqual(list(self.root.iterdir()), [target])
        self.assertEqual(target.read_bytes(), b"old")

    def test_duplicate_references_check_each_length_and_hash_only_once(self):
        data = b"one page"
        key = sha256(data).digest()
        page = self.root / (key.hex() + ".bin")
        page.write_bytes(data)
        entry = (key, len(data))
        with patch.object(_cache, "digest", wraps=_cache.digest) as digest:
            self.assertEqual(_cache.verified_pages(self.root, [entry, entry]), {page.name: page})
            digest.assert_called_once_with(page)
        self.assertIsNone(_cache.verified_pages(self.root, [entry, (key, len(data) + 1)]))
        self.assertEqual(_cache.verified_pages(self.root, []), {})

    def test_grid_recovers_one_page_without_replacing_others(self):
        source = self.root / "area"
        source.write_bytes(struct.pack("<iHH", 2, 128, 64) + bytes(range(128))*128 + bytes(range(128,256))*128)
        args = (source, self.root / "cache", self.root / "pages")
        index, pages = grid_pages.packed_grid(*args)
        self.assertEqual(len(pages), 2)
        a, b = pages.values()
        original = a.read_bytes()
        for damage in (lambda: a.write_bytes(bytes(len(original))), a.unlink):
            damage()
            with patch.object(_cache, "write", wraps=_cache.write) as write:
                self.assertEqual(grid_pages.packed_grid(*args), (index, pages))
                self.assertNotIn(b, [call.args[0] for call in write.call_args_list])
            self.assertEqual(a.read_bytes(), original)
        with patch.object(grid_pages, "build", side_effect=AssertionError("cache miss")):
            self.assertEqual(grid_pages.packed_grid(*args), (index, pages))
