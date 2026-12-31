"""机关运行缓存。原始 JSON、逐格支撑、移除段和开关组合均保持原件语义。"""
from hashlib import sha256
import json
import os
from pathlib import Path
import struct

from . import _cache, map_geometry

SIGNATURE = sha256(Path(__file__).read_bytes() + Path(map_geometry.__file__).read_bytes()).digest()


def build(frames, geometry, cells):
    doc = json.loads(frames)
    pool = bytearray()
    runs = bytearray()
    offsets = {}
    data = bytearray()
    segments = {}

    def store(pair, stride, compress):
        start, size = pair
        if start < 0 or size < 0 or size % stride or start + size > len(geometry):
            raise ValueError(f"机关段 {pair} 步长 {stride} 超出 {len(geometry)}")
        if size == 0:
            return [0, 0]
        key = (start, size, compress)
        if key not in segments:
            raw = geometry[start:start+size]
            if compress:
                packed = map_geometry.supports(raw, cells)
                if len(packed) < size:
                    raw = packed
            segments[key] = [len(data), len(raw)]
            data.extend(raw)
        return segments[key]

    def encode(frame, count):
        raw = bytes.fromhex(frame["flags"])
        if len(raw) != count or len(frame["flags"]) != 2 * count:
            raise ValueError(f"机关帧通行格 {len(raw)} 与轨道 {count} 不符")
        frame["flags"] = str(count)
        for start in range(0, count, 64):
            part = raw[start:start+64]
            if part not in offsets:
                offsets[part] = len(pool)
                pool.extend(part)
            runs.extend(struct.pack("<I", offsets[part]))
        frame["walls"] = store(frame["walls"], 36, False)
        frame["support"] = store(frame["support"], 44, True)

    # 初始移除需要逐字节匹配原件，不能用压缩后的支撑面代替。
    doc["remove"] = [store(s, stride, False) for s, stride in zip(doc["remove"], (36, 44), strict=True)]
    for gate in doc["gates"]:
        for action in ("open", "close"):
            for frame in gate[action]:
                encode(frame, len(gate["cells"]))
                if frame.get("combined") is not None:
                    encode(frame["combined"], len(gate["cells"]))
    for overlap in doc.get("overlaps", ()):
        for entry in overlap.get("geometry", ()):
            entry[:] = [store(entry[0], 36, False), store(entry[1], 44, True)]
    meta = json.dumps(doc, separators=(",", ":"), ensure_ascii=False, allow_nan=False).encode()
    header = struct.pack("<4sIII32s", b"GFR1", len(meta), len(runs), len(pool), sha256(data).digest())
    return header + meta + runs + pool, bytes(data)


def packed(folder, cache, cells):
    frames = (folder / "gate-frames.json").read_bytes()
    geometry = (folder / "gate-geometry.bin").read_bytes()
    key = sha256(SIGNATURE + struct.pack("<I", cells) + sha256(frames).digest() + sha256(geometry).digest()).hexdigest()
    cache.mkdir(exist_ok=True, parents=True)
    targets = [cache / (key + suffix) for suffix in (".frames", ".geometry")]
    stamp = cache / (key + ".stamp")
    if stamp.exists() and all(t.exists() for t in targets):
        if stamp.read_bytes() == b"".join(_cache.digest(t) for t in targets):
            return targets
    payload = build(frames, geometry, cells)
    for path, raw in zip(targets + [stamp], (*payload, b"".join(sha256(b).digest() for b in payload)), strict=True):
        tmp = path.with_suffix(path.suffix + f".{os.getpid()}.tmp")
        tmp.write_bytes(raw)
        tmp.replace(path)
    return targets


def runtime_table(raw):
    """只重编帧元数据，保留 GFR1 的几何摘要、索引与碰撞池。"""
    from .runtime_table import encode_json
    if raw[:4] != b"GFR1" or len(raw) < 48:
        raise ValueError("机关运行缓存缺少 GFR1 头")
    n, index, pool = struct.unpack_from("<III", raw, 4)
    if len(raw) != 48 + n + index + pool or index % 4:
        raise ValueError("机关缓存各段长度错误")
    meta = encode_json(raw[48:48+n])
    return b"GFR2" + struct.pack("<I", len(meta)) + raw[8:48] + meta + raw[48+n:]
