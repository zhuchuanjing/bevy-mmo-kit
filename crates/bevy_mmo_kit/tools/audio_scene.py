"""提取用户提供的 Unity 场景中启用的环境声源。坐标保持 Unity 世界坐标。"""
import math
from collections import defaultdict
from collections.abc import Callable

import numpy as np
import UnityPy

from .audio import checked_payload


def _ref(file, link):
    index = link["m_FileID"]
    if not 0 <= index <= len(file.externals):
        raise ValueError(f"{file.name} 引用文件索引 {index} 越界")
    name = file.externals[index-1].path if index else file.name
    return name.replace("\\", "/").rsplit("/", 1)[-1].casefold(), link["m_PathID"]


def _position(owner, transforms, objects):
    """从声源原点逐层变换，停用的任一父级都会使声源失效。"""
    pos = np.zeros(3)
    seen = set()
    while owner is not None:
        if owner in seen or owner not in transforms or owner not in objects:
            raise ValueError(f"场景声源层级缺失或循环 {owner}")
        seen.add(owner)
        if not objects[owner]["m_IsActive"]:
            return None
        parent, tr = transforms[owner]
        q = tr["m_LocalRotation"]
        axis = np.array([q[k] for k in "xyz"])
        pos *= [tr["m_LocalScale"][k] for k in "xyz"]
        pos += 2 * np.cross(axis, np.cross(axis, pos) + q["w"] * pos)
        pos += [tr["m_LocalPosition"][k] for k in "xyz"]
        owner = parent
    return pos.tolist()


def _settings(src, ctrl):
    delay = None
    if ctrl and ctrl["IsLoopWait"]:
        if ctrl["IsLoopRandom"]:
            delay = [ctrl["LoopWaitTime_RandomMin"], ctrl["LoopWaitTime_RandomMax"]]
        else:
            delay = [ctrl["LoopWaitTime"]] * 2
    result = dict(gain=src["m_Volume"], speed=src["m_Pitch"],
                  near=src["MinDistance"], far=src["MaxDistance"],
                  linear=src["rolloffMode"] == 1,
                  repeat=delay is None if ctrl else bool(src["Loop"]), delay=delay)
    if src["rolloffMode"] == 2:
        rows = [[k[f] for f in ("time", "value", "inSlope", "outSlope")]
                for k in src["rolloffCustomCurve"]["m_Curve"]]
        if (not rows or result["far"] <= 0 or not all(math.isfinite(v) for r in rows for v in r)
                or any(a[0] >= b[0] for a, b in zip(rows, rows[1:]))):
            raise ValueError("声源的自定义距离曲线无效")
        result["curve"] = rows
    elif src["rolloffMode"] not in (0, 1):
        raise ValueError(f"未知的声源衰减模式 {src['rolloffMode']}")
    return result


def extract(data: bytes, save: Callable[[str, bytes], str]) -> list[dict]:
    """save 接收场景内的相对键和原编码字节，返回该游戏的音频文件名。"""
    groups = defaultdict(dict)
    for obj in UnityPy.load(data).objects:
        kind = obj.type.name
        if kind in ("AudioSource", "MonoBehaviour", "Transform", "GameObject", "AudioClip"):
            key = obj.assets_file.name.casefold(), obj.path_id
            if key in groups[kind]:
                raise ValueError(f"场景中重复的 {kind} 标识 {key}")
            groups[kind][key] = (obj.assets_file, obj.read_typetree())
    objects = {k: d for k, (_, d) in groups["GameObject"].items()}
    owners = {k: _ref(f, d["m_GameObject"]) for k, (f, d) in groups["Transform"].items()}
    transforms = {}
    for key, (file, tr) in groups["Transform"].items():
        father = _ref(file, tr["m_Father"])
        if father[1] and father not in owners:
            raise ValueError(f"缺少场景父节点 {father}")
        transforms[owners[key]] = (owners[father] if father[1] else None, tr)
    scripts = {_ref(f, d["m_GameObject"]): d for f, d in groups["MonoBehaviour"].values()
               if "IsLoopWait" in d and d["m_Enabled"] and d["m_Script"]["m_PathID"]}
    clips = {}
    sources = []
    for file, src in groups["AudioSource"].values():
        link = _ref(file, src["m_audioClip"])
        if not link[1] or not src["m_Enabled"] or not src["m_PlayOnAwake"] or src["Mute"]:
            continue
        owner = _ref(file, src["m_GameObject"])
        pos = _position(owner, transforms, objects)
        if pos is None:
            continue
        if link not in clips:
            if link not in groups["AudioClip"]:
                raise ValueError(f"场景缺少声源引用的 AudioClip {link}")
            _, clip = groups["AudioClip"][link]
            raw = checked_payload(clip["m_Type"], bytes(clip["m_AudioData"]))
            clips[link] = save(f"{link[1]}/{clip['m_Name']}", raw)
        sources.append(dict(file=clips[link], pos=pos, **_settings(src, scripts.get(owner))))
    return sources
