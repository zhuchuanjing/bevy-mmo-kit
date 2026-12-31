import tempfile
import unittest
from pathlib import Path

import brotli
from .wasm_http import prepare, representation, accepts_br


class WasmHttp(unittest.TestCase):
    def test_negotiation(self):
        for header in ["", "gzip", "br;q=0, *;q=1", "br;q=0.2,identity;q=0.9", "br;q=NaN"]:
            self.assertFalse(accepts_br(header), header)
        for header in ["gzip, deflate, br, zstd", "BR", "*;q=0.7", "br;q=1.0, gzip"]:
            self.assertTrue(accepts_br(header), header)

    def test_build_and_replace(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "demo.wasm"
            data = b"\0asm\x01\0\0\0"
            path.write_bytes(data)
            self.assertEqual(representation(path, "br"), path)
            prepare(path)
            self.assertEqual(representation(path, "identity"), path)
            self.assertEqual(brotli.decompress(representation(path, "br").read_bytes()), data)
            path.write_bytes(data + b"\0\x03\x02ab")
            with self.assertRaises(ValueError):
                representation(path, "br")
            prepare(path, quality=11)
            self.assertEqual(brotli.decompress(representation(path, "br").read_bytes()), path.read_bytes())
            Path(str(path) + ".br").write_bytes(b"corrupt")
            with self.assertRaises(ValueError):
                representation(path, "br")
