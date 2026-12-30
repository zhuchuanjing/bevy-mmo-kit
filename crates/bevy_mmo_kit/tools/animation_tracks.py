"""将动作每根骨骼的三种关键帧数放在表头，关键帧按原顺序存为连续小端 f32。"""
import math
import struct


def encode(tracks):
    table = bytearray(struct.pack("<4sI", b"TRK1", len(tracks)))
    data = bytearray()
    for index, track in enumerate(tracks):
        if not isinstance(track, dict) or track.keys() - {"t", "q", "s"}:
            raise ValueError(f"骨骼 {index} 的轨道字段无效")
        for field, width in (("t", 4), ("q", 5), ("s", 4)):
            keys = track.get(field, ())
            table.extend(struct.pack("<I", len(keys)))
            previous = -math.inf
            for key in keys:
                if len(key) != width or not all(math.isfinite(v) for v in key) or key[0] < previous:
                    raise ValueError(f"骨骼 {index} 的 {field} 关键帧无效")
                data.extend(struct.pack("<" + "f" * width, *key))
                previous = key[0]
    return bytes(table + data)


def bake(source):
    import msgpack
    obj = msgpack.unpackb(source, strict_map_key=False)
    count = 0

    def visit(value):
        nonlocal count
        if isinstance(value, list):
            for child in value:
                visit(child)
        elif isinstance(value, dict):
            if "duration" in value and "tracks" in value:
                value["tracks"] = encode(value["tracks"])
                count += 1
            else:
                for child in value.values():
                    visit(child)

    visit(obj)
    if not count:
        raise ValueError("动作包中没有骨骼轨道")
    return msgpack.packb(obj, use_bin_type=True), count


def packed_tracks(source, cache):
    from hashlib import sha256
    from pathlib import Path
    from .map_geometry import _write
    raw = source.read_bytes()
    digest = sha256(Path(__file__).read_bytes())
    digest.update(raw)
    folder = cache / digest.hexdigest()
    target = folder / source.name
    stamp = folder / "sha256"
    if target.is_file() and stamp.is_file() and sha256(target.read_bytes()).digest() == stamp.read_bytes():
        return target
    try:
        data, _ = bake(raw)
    except ValueError as error:
        raise ValueError(f"{source} {error}") from error
    folder.mkdir(parents=True, exist_ok=True)
    _write(target, data)
    _write(stamp, sha256(data).digest())
    return target
