"""由 Unity 地形密度生成 Bevy 草簇几何，不加载、导出或登记美术资源。"""
from hashlib import sha256

import numpy as np


def _array(name, raw, shape, dtype, expected):
    rows, cols = shape
    if rows < 1 or cols < 1 or len(raw) != rows * cols * np.dtype(dtype).itemsize:
        raise ValueError(f"{name} 尺寸 {rows}×{cols}、格式 {dtype} 与 {len(raw)} 字节不符")
    actual = sha256(raw).hexdigest()
    if actual != expected:
        raise ValueError(f"{name} SHA256 {actual}，清单为 {expected}")
    return np.frombuffer(raw, dtype).reshape(rows, cols)


def _rgb(color):
    return np.array([color["r"], color["g"], color["b"]])


def batches(info, height_bytes, read_density):
    """每个原型返回 (贴图编号, 分块数组列表)。每行是 x,y,-z,dx,dz,h,r,g,b。"""
    size = np.asarray(info["size"], dtype=float)
    origin = np.asarray(info["origin"], dtype=float)
    if (size.shape != (2,) or origin.shape != (2,) or not np.isfinite(origin).all()
            or not np.isfinite(size).all() or (size <= 0).any()):
        raise ValueError(f"地形范围 {size} 或原点 {origin} 无效")
    heights = _array("height.bin", height_bytes, info["grid"], "<f4", info["height"])
    if min(heights.shape) < 2 or not np.isfinite(heights).all():
        raise ValueError(f"height.bin 高度网格 {heights.shape} 无效")
    tint = _rgb(info["wind"]["WavingGrassTint"])
    # 延续 Scene.details 的随机序列。按原型顺序消费，不能按贴图编号排序。
    rng = np.random.default_rng(1)
    for i, row in enumerate(info["grass"]):
        texture = row["id"]
        layer = row["params"]
        if row["index"] != i or layer["prototypeTexture"]["m_PathID"] != texture or layer["usePrototypeMesh"]:
            raise ValueError(f"草簇 {texture} 原型 {i} 次序、贴图或网格类型不符")
        grid = _array(f"grass-{texture}.u16", read_density(texture), row["shape"], "<u2", row["density"])
        n = int(grid.sum())
        if n != row["count"]:
            raise ValueError(f"草簇 {texture} 实际 {n}，清单为 {row['count']}")
        if not n:
            yield texture, []
            continue
        # 密度以 Z 为行，地形高度以 X 为行，草根按地形三角面取值。
        z, x = np.unravel_index(np.repeat(np.arange(grid.size), grid.ravel()), grid.shape)
        fraction = (np.column_stack((x, z)) + rng.random((n, 2))) / grid.shape[::-1]
        local = fraction * size
        x, z = (local + origin).T
        u, v = (fraction * (np.asarray(heights.shape) - 1)).T
        a, b = u.astype(int), v.astype(int)
        du, dv = u - a, v - b
        y = (heights[a, b] * np.maximum(0, 1 - du - dv)
             + heights[a + 1, b] * np.minimum(du, 1 - dv)
             + heights[a, b + 1] * np.minimum(dv, 1 - du)
             + heights[a + 1, b + 1] * np.maximum(0, du + dv - 1))
        width = rng.uniform(*sorted((layer["minWidth"], layer["maxWidth"])), n)
        height = rng.uniform(*sorted((layer["minHeight"], layer["maxHeight"])), n)
        angle = rng.uniform(0, np.pi, n)
        dry, healthy = _rgb(layer["dryColor"]), _rgb(layer["healthyColor"])
        spread = layer["noiseSpread"]
        mix = 0.5 + 0.25 * (np.sin(x * spread) + np.cos(z * spread))
        color = (dry + (healthy - dry) * mix[:, None]) * tint
        stems = np.column_stack((x, y, -z, np.cos(angle) * width / 2, np.sin(angle) * width / 2, height, color ** 2.2))
        chunks = (local // 32).astype(np.int32)
        ids = chunks[:, 0] * (int(size[1] // 32) + 1) + chunks[:, 1]
        yield texture, [stems[ids == key].astype("<f4") for key in np.unique(ids)]
