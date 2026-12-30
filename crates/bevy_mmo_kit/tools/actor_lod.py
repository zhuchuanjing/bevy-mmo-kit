"""将角色、装备、坐骑分件的中远档索引放入其原有下载单元。"""
from hashlib import sha256
import json
from pathlib import Path
import struct
import subprocess

import numpy as np

from . import lod_pages
from .map_geometry import _write


def bake_actor(model, program, *, binary):
    parts = []
    jobs = bytearray()

    def collect(obj):
        if isinstance(obj, list):
            for item in obj:
                if isinstance(item, (dict, list)):
                    collect(item)
        elif isinstance(obj, dict):
            if not {"pos", "norm", "uv", "indices", "joints", "joint_ids", "weights", "inv"} <= obj.keys():
                for key, child in obj.items():
                    if key not in ("tracks", "nodes", "clips", "bones", "actions"):
                        collect(child)
                return
            if "lod" in obj:
                raise ValueError(f"分件 {obj.get('name')} 已包含 LOD")
            pos = np.asarray(obj["pos"], dtype="<f4")
            ids = np.asarray(obj["indices"], dtype="<u4")
            if not len(pos) or pos.shape != (len(pos), 3) or not np.isfinite(pos).all():
                raise ValueError(f"分件 {obj.get('name')} 顶点无效")
            if ids.ndim != 1 or ids.size % 3 or (ids.size and ids.max() >= len(pos)):
                raise ValueError(f"分件 {obj.get('name')} 索引无效")
            parts.append((obj, 2 if len(pos) <= 65536 else 4))
            jobs.extend(struct.pack("<3I", 5, len(pos), len(ids)))
            jobs.extend(pos.tobytes())
            jobs.extend(ids.tobytes())

    collect(model)
    if not parts:
        return 0
    raw = subprocess.run([program], input=jobs, stdout=subprocess.PIPE, check=True).stdout
    cursor = 0
    for part, width in parts:
        start = cursor
        for _ in range(2):
            n, = struct.unpack_from("<I", raw, cursor)
            cursor += 4 + n * width
        levels = b"ALD1" + raw[start:cursor]
        part["lod"] = levels if binary else list(levels)
    if cursor != len(raw):
        raise ValueError(f"角色 LOD 读取 {cursor}，实际 {len(raw)}")
    return len(parts)


def packed_actor(source, cache, program):
    """相同原件只处理一次，保持原始 MessagePack 浮点宽度和 JSON 字段。"""
    binary = source.suffix == ".bin"
    raw = source.read_bytes()
    digest = sha256(Path(__file__).read_bytes() + lod_pages.SIGNATURE)
    digest.update(raw)
    folder = cache / digest.hexdigest()
    target = folder / source.name
    stamp = target.with_suffix(target.suffix + ".sha256")
    if target.is_file() and stamp.is_file() and sha256(target.read_bytes()).digest() == stamp.read_bytes():
        return target
    if binary:
        import msgpack
        model = msgpack.unpackb(raw, strict_map_key=False)
        single = msgpack.packb(model, use_single_float=True, use_bin_type=True) == raw
        if not single and msgpack.packb(model, use_bin_type=True) != raw:
            raise ValueError(f"{source} 含无法原样重组的 MessagePack 数值")
    else:
        model = json.loads(raw)
    try:
        count = bake_actor(model, program, binary=binary)
    except ValueError as err:
        raise ValueError(f"{source} {err}") from err
    if not count:
        return source
    data = (msgpack.packb(model, use_single_float=single, use_bin_type=True)
            if binary else json.dumps(model, ensure_ascii=False, separators=(",", ":")).encode())
    folder.mkdir(parents=True, exist_ok=True)
    _write(target, data)
    _write(stamp, sha256(data).digest())
    return target
