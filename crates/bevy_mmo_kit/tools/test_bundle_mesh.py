"""共用角色资源读取器的主引用校验。"""
from collections import defaultdict
from types import SimpleNamespace
import unittest
from .unity_scene import Scene


class MainMesh(unittest.TestCase):
    def setUp(self):
        self.scene = Scene.__new__(Scene)
        self.scene.kinds = defaultdict(list)
        meshes = [SimpleNamespace(path_id=i, type=SimpleNamespace(name="Mesh")) for i in [4, 2, 3]]
        self.scene.kinds["Mesh"] = meshes
        self.scope = SimpleNamespace(objects={m.path_id: m for m in meshes}, externals=[])
        self.bundle = SimpleNamespace(assets_file=self.scope)
        self.scene.kinds["AssetBundle"] = [self.bundle]
        self.ref = {"m_FileID": 0, "m_PathID": 3}
        self.scene.records = {id(self.bundle): {"m_MainAsset": {"asset": self.ref}}}

    def test_main_reference(self):
        self.assertEqual(self.scene.main_mesh("actor.mesh").path_id, 3)
        self.ref["m_PathID"] = 4
        self.assertEqual(self.scene.main_mesh("actor.mesh").path_id, 4)

    def test_single_mesh(self):
        self.scene.kinds["Mesh"] = [self.scope.objects[2]]
        self.scene.kinds["AssetBundle"] = []
        self.assertEqual(self.scene.main_mesh("actor.mesh").path_id, 2)

    def test_invalid_pointer(self):
        self.scope.objects[8] = SimpleNamespace(type=SimpleNamespace(name="Transform"))
        for file_id, path_id in [(0, 0), (0, 8), (0, 99), (1, 2), (-1, 3), (None, 3)]:
            self.ref.update(m_FileID=file_id, m_PathID=path_id)
            with self.assertRaisesRegex(ValueError, "actor.mesh AssetBundle.m_MainAsset.asset"):
                self.scene.main_mesh("actor.mesh")
        self.scene.records[id(self.bundle)] = {}
        with self.assertRaisesRegex(ValueError, "actor.mesh AssetBundle.m_MainAsset.asset"):
            self.scene.main_mesh("actor.mesh")
