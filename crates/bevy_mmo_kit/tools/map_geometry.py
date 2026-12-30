"""运行包高度与支撑面。原件只读，量化误差逐点核对，机关精确格保留原始位。"""
from hashlib import sha256
import math
import os
from pathlib import Path
import struct
import tempfile

SUPPORT = b"\xff\xff\xff\xffSRF1"
HEIGHT = b"\xff\xff\xff\xffHGT1"
HEADER = struct.Struct("<8sIIdd")
RUN = struct.Struct("<IHBB")
FLOAT = struct.Struct("<f")
LIMIT = 0.002


def _scale(values):
    if not all(map(math.isfinite, values)):
        raise ValueError("存在非有限高度")
    low = min(values, default=0.)
    step = (max(values, default=low) - low) / 65535
    if step > 2 * LIMIT:
        raise ValueError(f"高度量化步长 {step} 米超过限制")
    return low, step


def _quantize(value, low, step):
    q = round((value - low) / step) if step else 0
    restored, = FLOAT.unpack(FLOAT.pack(low + q * step))
    if abs(restored - value) > LIMIT:
        raise ValueError(f"高度 {value} 还原为 {restored}，误差超过 {LIMIT} 米")
    return q


def heights(raw, grid):
    x, z = grid
    if min(grid) < 2 or len(raw) != x * z * 4:
        raise ValueError(f"高度网格 {grid} 实际 {len(raw)} 字节")
    values = struct.unpack(f"<{x*z}f", raw)
    low, step = _scale(values)
    samples = [_quantize(v, low, step) for v in values]
    return HEADER.pack(HEIGHT, x, z, low, step) + struct.pack(f"<{len(samples)}H", *samples)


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
