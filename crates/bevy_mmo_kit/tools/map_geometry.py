"""运行包高度与支撑面。原件只读，高度字典和机关精确格保留原始位。"""
from hashlib import sha256
import math
import os
from pathlib import Path
import struct
import tempfile

SUPPORT = b"\xff\xff\xff\xffSRF1"
HEIGHT = b"\xff\xff\xff\xffHGT2"
HEADER = struct.Struct("<8sIII")
RUN = struct.Struct("<IHBB")
FLOAT = struct.Struct("<f")


def heights(raw, grid):
    """按原始位去重，按高度排序。相邻索引差分，低字节和高字节分开存放。"""
    x, z = grid
    if min(grid) < 2 or len(raw) != x * z * 4:
        raise ValueError(f"高度网格 {grid} 实际 {len(raw)} 字节")
    unique = dict.fromkeys(bits for bits, in struct.iter_unpack("<4s", raw))
    if len(unique) > 65536 or not all(math.isfinite(FLOAT.unpack(b)[0]) for b in unique):
        raise ValueError(f"高度字典 {len(unique)} 项，超过 16 位容量或含非有限值")
    palette = {b: i for i, b in enumerate(sorted(unique, key=FLOAT.unpack))}
    low, high = bytearray(), bytearray()
    previous = 0
    for bits, in struct.iter_unpack("<4s", raw):
        index = palette[bits]
        delta = (index - previous) & 65535
        low.append(delta & 255)
        high.append(delta >> 8)
        previous = index
    return HEADER.pack(HEIGHT, x, z, len(palette)) + b"".join(palette) + low + high


def supports(raw, cells, removed=b""):
    if len(raw) % 44 or not 0 < cells <= 0xffffffff or len(removed) % 44:
        raise ValueError(f"支撑面原件长度 {len(raw)}，格数 {cells}，机关长度 {len(removed)}")
    required = {r for r, in struct.iter_unpack("<44s", removed)}
    if len(required) * 44 != len(removed):
        raise ValueError("重复机关移除格")
    palette = {}
    seen = set()
    triangles = {}
    rows = bytearray()
    samples = []

    def flush():
        if not samples:
            return
        # 重复高度和首次连续出现的高度都只写一个下标。
        count = len(samples)
        mode = 0
        if count > 1 and min(samples) == max(samples):
            mode = 1
        elif count > 1 and all(v == samples[0] + i for i, v in enumerate(samples)):
            mode = 2
        rows.extend(RUN.pack(first, current, bank, count | (mode << 6)))
        if mode:
            rows.extend(struct.pack("<H", samples[0]))
        else:
            rows.extend(struct.pack(f"<{count}H", *samples))
        samples.clear()

    for n, (cell, bits, tri) in enumerate(struct.iter_unpack("<I4s36s", raw)):
        if cell >= cells or cell in seen:
            raise ValueError(f"第 {n} 条支撑格 {cell}/{cells} 重复或越界")
        seen.add(cell)
        if tri not in triangles:
            if not all(map(math.isfinite, struct.unpack("<9f", tri))):
                raise ValueError(f"支撑格 {cell} 三角形坐标非有限")
            triangles[tri] = len(triangles)
        index = triangles[tri]
        if index > 65535:
            raise ValueError(f"三角形索引 {index} 超出 16 位")
        if not math.isfinite(FLOAT.unpack(bits)[0]):
            raise ValueError(f"支撑格 {cell} 高度非有限")
        if required and (record := raw[n*44:n*44+44]) in required:
            required.remove(record)
            flush()
            rows.extend(RUN.pack(cell, index, 0, 0) + bits)
            continue
        page, q = divmod(palette.setdefault(bits, len(palette)), 65536)
        if page > 255:
            raise ValueError(f"高度字典页号 {page} 超出 8 位")
        if samples and (page != bank or index != current or first + len(samples) != cell or len(samples) == 63):
            flush()
        if not samples:
            first, current, bank = cell, index, page
        samples.append(q)
    flush()
    if required:
        raise ValueError("机关移除格与原件不符")
    header = struct.pack("<8sIII", SUPPORT, len(seen), len(triangles), len(palette))
    return header + b"".join(triangles) + b"".join(palette) + rows



WALL = b"\xff\xff\xff\xffWAL1"


def walls(raw, grid, removed=b""):
    """离线构建四米墙面桶，原位匹配机关记录；保留每个桶中的三角形次序与浮点位。"""
    from collections import Counter
    w, h = grid
    if not (0 < w <= 8192 and 0 < h <= 8192) or len(raw) % 36 or len(removed) % 36:
        raise ValueError(f"墙面 {len(raw)} 字节，移除 {len(removed)} 字节，网格 {grid}")
    take = Counter(removed[i:i+36] for i in range(0, len(removed), 36))
    buckets = {}
    for start in range(0, len(raw), 36):
        tri = raw[start:start+36]
        if take[tri]:
            take[tri] -= 1
            continue
        points = struct.unpack("<9f", tri)
        if not all(abs(c) <= 16384 for c in points):
            raise ValueError(f"墙面偏移 {start} 坐标无效")
        x, z = points[::3], points[2::3]
        for u in range(math.floor(max(0, min(x))/4), math.floor(min(w/2, max(x))/4)+1):
            for v in range(math.floor(max(-h/2, min(z))/4), math.floor(min(0, max(z))/4)+1):
                buckets.setdefault((u, v), bytearray()).extend(tri)
    if any(take.values()):
        raise ValueError("场景和机关墙面版本不符")
    out = bytearray(struct.pack("<8sHHI32s", WALL, w, h, len(buckets), sha256(removed).digest()))
    for (u, v), data in sorted(buckets.items()):
        verts = [p for p, in struct.iter_unpack("<12s", data)]
        unique = dict.fromkeys(verts)
        if len(unique) <= 256 and len(unique)*12 + len(verts) < len(data):
            ids = {p: i for i, p in enumerate(unique)}
            out.extend(struct.pack("<hhII", u, v, len(ids), len(verts)))
            out.extend(b"".join(ids))
            out.extend(bytes(ids[p] for p in verts))
        else:
            out.extend(struct.pack("<hhII", u, v, len(verts), 0))
            out.extend(data)
    return bytes(out)


def _write(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        stream.write(data)
    os.replace(stream.name, path)


def packed_file(source: Path, cache: Path, grid, *, removed=b"") -> Path:
    """按原件内容和网格缓存，复用前核对产物摘要。"""
    raw = source.read_bytes()
    key = sha256(Path(__file__).read_bytes())
    key.update(repr((source.name, tuple(grid), len(removed))).encode())
    key.update(removed)
    key.update(raw)
    folder = cache / key.hexdigest()
    output = folder / source.name
    stamp = folder / "sha256"
    if output.is_file() and stamp.is_file() and sha256(output.read_bytes()).digest() == stamp.read_bytes():
        return output
    try:
        if source.name == "height.bin":
            data = heights(raw, grid)
        elif source.name == "walls.bin":
            data = walls(raw, grid, removed)
        elif source.name == "surfaces.bin":
            data = supports(raw, math.prod(grid), removed)
        else:
            raise ValueError("未知地图数据文件")
    except ValueError as error:
        raise ValueError(f"{source} {error}") from error
    folder.mkdir(parents=True, exist_ok=True)
    _write(output, data)
    _write(stamp, sha256(data).digest())
    return output
