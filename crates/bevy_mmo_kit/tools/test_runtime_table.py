"""运行表编码边界、共享字段序号和批次偏移。"""
from hashlib import sha256
import struct
import unittest
import zlib

from batches import rebuild_web_batches
from resource_index import install_tables
from runtime_table import encode, encode_json


class RuntimeTable(unittest.TestCase):
    def test_text_and_layout_ids_are_dense(self):
        # 已过滤的短字符串排序更靠前，不能在字符串池中留下空号。
        raw = encode([{"id": 1, "s": "字典表", "x": ""}, {"id": 2, "s": "字典表", "x": ""}, ""])
        self.assertEqual(raw[:12], struct.pack("<4sII", b"RDT1", len(raw)-12, zlib.crc32(raw[12:])))
        self.assertEqual(raw[12:], b"\1\11" + "字典表".encode() +
                         b"\1\3\2id\1s\1x\x23\x40\x81\x0c\0\x0d\0\x40\x82\x0c\0\x0d\0\x0d\0")

    def test_depth_matches_decoder(self):
        encode_json("[" * 96 + "0" + "]" * 96)
        with self.assertRaises(ValueError):
            encode_json("[" * 97 + "]" * 97)

    def test_numbers_and_input(self):
        self.assertEqual(encode_json("-0"), encode(-0.0))
        self.assertNotEqual(encode(0.0), encode(-0.0))
        self.assertNotEqual(encode(1), encode(1.0))
        for bad in ('{"a":1,"a":2}', 'NaN', '1e1000', 'Infinity'):
            with self.assertRaises(ValueError):
                encode_json(bad)
        for x in [0.1, 1.1e-11, -312.270016, 1.23456789012345, -0.0, 1e80]:
            raw = encode(x)
            tag = raw[14]
            if 17 <= tag <= 28:
                decoded = struct.unpack("<i", raw[15:])[0] / 10 ** (tag - 16)
            else:
                decoded = struct.unpack({10:"<f", 11:"<d"}[tag], raw[15:])[0]
            self.assertEqual(decoded.hex(), x.hex())

    def test_manifest_and_batch_aliases(self):
        before = [["x", 2], ["y", 2], ["z", 2]]
        doc = dict(files=before, stages={"one":before, "two":[before[0]]},
                   web_batches={"old":[[0,1],[2,1]]})
        install_tables(doc, {"x": ("t.rdt", 3)})
        self.assertEqual(doc["stages"]["two"], [["x",3]])
        data, out = {"x": b"123", "y": b"45"}, {}
        rebuild_web_batches(doc, {"x"}, data.__getitem__, lambda name, body, _: out.update({name: body}))
        key = "batches/" + sha256(b"12345").hexdigest() + ".bin"
        self.assertEqual(out, {key:b"12345"})
        self.assertEqual(doc["web_batches"], {key:[[0,1]], "old":[[2,1]]})
        with self.assertRaises(ValueError):
            install_tables(doc, {})
