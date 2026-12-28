import hashlib
import unittest

from .batches import chunks, digest_batches, web_batches


class Batches(unittest.TestCase):
    def test_boundaries_and_lengths(self):
        data = {"a": b"123", "b": b"45678"}
        parts = list(chunks([("a", 3), ("b", 5)], data.__getitem__, 4))
        self.assertEqual(parts, [(b"123", [["a", 0, 3]]), (b"4567", [["b", 0, 4]]), (b"8", [["b", 4, 1]])])
        with self.assertRaisesRegex(ValueError, "a 实际长度 3"):
            list(chunks([("a", 4)], data.__getitem__))

    def test_matching_scope_format_and_content(self):
        files = [[key, 1] for key in "abcdefgh"]
        manifest = {"files": files, "stages": {"start": files, "other": files[4:5], "skip": files[:1]}}
        output = []
        web_batches(manifest, lambda key: b"x", lambda name, body: output.append(bytes(body)),
                    stage=lambda tag: tag != "skip", group=lambda key: None if key == "h" else "ab" if key < "c" else "cd" if key < "e" else "efg")
        self.assertEqual(output, [b"xx"])
        self.assertEqual(list(manifest["web_batches"].values()), [[[0, 1], [2, 3], [5, 6]]])

    def test_digest_alias_and_loose_file(self):
        data = {"a": b"a", "b": b"b", "c": b"a", "other": b"long"}
        hashes = {k: hashlib.sha256(v).hexdigest() for k, v in data.items()}
        out = {}
        def pack():
            return digest_batches(hashes, data.__getitem__, out.__setitem__, group=lambda _: 0, limit=4)
        index = pack()
        self.assertEqual(len(index["files"]), 3)
        self.assertEqual(list(index["web_batches"].values()), [[[0, 1]]])
        self.assertEqual(list(out.values()), [b"ab", b"long"])
        data["c"] = b"x"
        with self.assertRaisesRegex(ValueError, "c 长度"):
            pack()
