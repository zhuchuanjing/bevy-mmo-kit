"""同名子树的动画时钟和相对寻址。"""
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from . import prefab


class AnimationOwners(unittest.TestCase):
    def test_relative_tracks_stay_inside_owner(self):
        nodes = [dict(id=i, parent=p, name=n) for i,(p,n) in enumerate([
            (None, "root"), (0, "arm"), (1, "ring"), (0, "arm"), (3, "ring"), (3, "ring")])]
        component = SimpleNamespace(assets_file=None)
        clip = SimpleNamespace(path_id=42)
        curve = dict(m_Curve=[dict(time=1., value=1., inSlope=0., outSlope=0.)])
        def read(obj):
            if obj is component:
                return dict(m_Enabled=True, m_PlayAutomatically=True, m_Animation=dict(m_PathID=42), m_WrapMode=2)
            return dict(m_Compressed=False, m_Events=[], m_CompressedRotationCurves=[],
                        m_PositionCurves=[], m_ScaleCurves=[], m_RotationCurves=[],
                        m_FloatCurves=[dict(path="ring", curve=curve, attribute="_MainTex.offset.x", classID=21)])
        scene = SimpleNamespace(read=read, get=lambda *_: clip)
        parts = [{}, {111: component}, {23: None}, {111: component}, {23: None}, {23: None}]
        with patch.object(prefab, "hierarchy", return_value=(nodes, parts, {})) as hierarchy:
            graph, _, missing = prefab.animation(scene, duplicate_names=True)
            hierarchy.assert_called_once_with(scene, duplicate_names=True)
        self.assertEqual(missing, [])
        self.assertEqual([c["owner"] for c in graph["clips"]], [1, 3])
        self.assertEqual([nodes[i]["track"]["clip"] for i in (2, 4)], [0, 1])
        self.assertNotIn("track", nodes[5])
