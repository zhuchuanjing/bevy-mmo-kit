"""内存场景覆盖音源开关、跨文件引用和层级变换。"""
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from .audio_scene import extract
from .test_audio import silence


def link(path, file=0):
    return dict(m_PathID=path, m_FileID=file)


def transform(owner, father, x, scale=1):
    return dict(m_GameObject=link(owner), m_Father=link(father),
                m_LocalPosition=dict(x=x, y=1., z=2.),
                m_LocalRotation=dict(x=0., y=0., z=0., w=1.),
                m_LocalScale=dict(x=scale, y=scale, z=scale))


class SceneTests(unittest.TestCase):
    def setUp(self):
        self.files = [SimpleNamespace(name="Level", externals=[SimpleNamespace(path="Map.SharedAssets")]),
                      SimpleNamespace(name="map.sharedassets", externals=[])]
        self.objects = []
        self.parent = self.add("GameObject", 1, dict(m_IsActive=True))
        self.add("GameObject", 2, dict(m_IsActive=True))
        self.root = self.add("Transform", 3, transform(1, 0, 10., 2.))
        self.add("Transform", 4, transform(2, 3, 5.))
        self.source = self.add("AudioSource", 5, dict(
            m_GameObject=link(2), m_audioClip=link(7, 1), m_Enabled=True,
            m_PlayOnAwake=True, Mute=False, Loop=True, m_Volume=.25, m_Pitch=1.,
            MinDistance=0., MaxDistance=50., rolloffMode=2,
            rolloffCustomCurve={"m_Curve": [
                dict(time=0., value=1., inSlope=0., outSlope=-1.),
                dict(time=1., value=0., inSlope=-1., outSlope=0.),
            ]}))
        self.ctrl = self.add("MonoBehaviour", 6, dict(
            m_GameObject=link(2), m_Script=link(8, 1), m_Enabled=True, IsLoopWait=True,
            IsLoopRandom=True, LoopWaitTime=20., LoopWaitTime_RandomMin=5., LoopWaitTime_RandomMax=25.))
        self.add("AudioClip", 7, dict(m_Name="blank", m_Type=20, m_AudioData=silence()), 1)

    def add(self, kind, path, fields, file=0):
        self.objects.append(SimpleNamespace(assets_file=self.files[file], type=SimpleNamespace(name=kind),
                                            path_id=path, read_typetree=lambda: fields))
        return fields

    def run_scene(self):
        with patch("tools.audio_scene.UnityPy.load", return_value=SimpleNamespace(objects=self.objects)):
            return extract(b"", lambda key, data: key if data == silence() else None)

    def test_transform_curve_and_wait(self):
        self.root["m_LocalRotation"].update(y=1., w=0.)
        row, = self.run_scene()
        self.assertEqual(row["pos"], [0., 3., -2.])
        self.assertEqual(row["file"], "7/blank")
        self.assertEqual(row["curve"], [[0., 1., 0., -1.], [1., 0., -1., 0.]])
        self.assertEqual(row["delay"], [5., 25.])
        self.assertFalse(row["repeat"])
        self.ctrl["IsLoopRandom"] = False
        self.assertEqual(self.run_scene()[0]["delay"], [20., 20.])
        self.ctrl["m_Enabled"] = False
        self.assertTrue(self.run_scene()[0]["repeat"])
        self.assertIsNone(self.run_scene()[0]["delay"])

    def test_disabled_and_muted(self):
        for name in ("Mute", "m_Enabled", "m_PlayOnAwake"):
            self.source[name] = not self.source[name]
            self.assertEqual(self.run_scene(), [])
            self.source[name] = not self.source[name]
        self.parent["m_IsActive"] = False
        self.assertEqual(self.run_scene(), [])

    def test_dangling_and_cyclic(self):
        self.root["m_Father"] = link(4)
        with self.assertRaises(ValueError):
            self.run_scene()
        self.root["m_Father"] = link(0)
        self.source["m_audioClip"] = link(7)
        with self.assertRaises(ValueError):
            self.run_scene()
