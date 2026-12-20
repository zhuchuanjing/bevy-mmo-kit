"""场景物件转换要保持审核清单和实际内容一致。"""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import numpy as np
from .scenery_bin import POSITION_STEP, convert_objects, decode_batch


class SceneFiles(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.source = Path(tmp.name) / "objects.bin"
        self.index = Path(tmp.name) / "props.json"
        self.points = np.arange(30, dtype="<f4").reshape(3, 10)
        self.points[:, 7:] = [1., 0.25, 0.]
        self.faces = np.array([0, 2, 1], dtype="<u4")
        self.raw = self.points.tobytes() + self.faces.tobytes()
        self.source.write_bytes(self.raw)
        self.meta = dict(pieces=[dict(vertices=3, indices=3)],
                         files={"objects.bin": hashlib.sha256(self.raw).hexdigest(), "grass.bin": "keep"})
        self.index.write_text(json.dumps(self.meta))

    def test_paired_files(self):
        count, before, after = convert_objects(self.source, self.index)
        self.assertEqual((count, before, after), (1, len(self.raw), self.source.stat().st_size))
        data = self.source.read_bytes()
        self.meta["files"]["objects.bin"] = hashlib.sha256(data).hexdigest()
        self.assertEqual(json.loads(self.index.read_text()), self.meta)
        vertices, indices, end = decode_batch(data, 0, 3, 3)
        self.assertEqual(end, len(data))
        np.testing.assert_array_equal(indices, self.faces)
        # 位置落在 2^-9 米网格上，UV 按批量化；顶点色恒定，量化后无损。
        self.assertLessEqual(np.abs(vertices[:, :3] - self.points[:, :3]).max(), POSITION_STEP / 2)
        self.assertLessEqual(np.abs(vertices[:, 3:7] - self.points[:, 3:7]).max(),
                             np.ptp(self.points[:, 3:7], axis=0).max() / 65535)
        np.testing.assert_array_equal(vertices[:, 7:], self.points[:, 7:])

    def test_modified_source(self):
        self.source.write_bytes(self.raw[::-1])
        with self.assertRaises(ValueError):
            convert_objects(self.source, self.index)
        self.assertEqual(self.raw[::-1], self.source.read_bytes())
        self.assertEqual(json.loads(self.index.read_text()), self.meta)

    def test_failed_manifest_write(self):
        replace = Path.replace
        def fail_index(path, dest):
            if dest == self.index:
                raise OSError("test")
            return replace(path, dest)
        with patch.object(Path, "replace", fail_index), self.assertRaises(OSError):
            convert_objects(self.source, self.index)
        self.assertEqual(self.raw, self.source.read_bytes())
        self.assertEqual(json.loads(self.index.read_text()), self.meta)


if __name__ == "__main__":
    unittest.main()
