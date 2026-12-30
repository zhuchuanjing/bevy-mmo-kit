"""按空间地址打包九浮点草簇，保留清单顺序与每簇的原始位。"""
from hashlib import sha256
import struct

import numpy as np


def build(batches, data, heights, grid, origin, size):
    field = np.frombuffer(heights, "<f4").reshape(grid[1], grid[0])
    if not np.isfinite(field).all() or min(size) <= 0 or min(grid) < 2:
        raise ValueError("植被地形高度或范围无效")
    out = bytearray(struct.pack("<8sII", b"\xff"*4+b"GSP1", len(batches), len(data)))
    offset = 0
    cells, spans = {}, []
    scale = (np.array(grid) - 1) / np.array(size)
    for i, batch in enumerate(batches):
        n = batch["count"]
        if n <= 0:
            raise ValueError(f"植被第 {i} 批数量 {n} 无效")
        stems = np.frombuffer(data, "<f4", n*9, offset).reshape(n, 9)
        if not np.isfinite(stems).all():
            raise ValueError(f"植被第 {i} 批含非有限值")
        # 保守覆盖面向相机的草片、交叉叶片和弯曲叶尖，草根最低处取覆盖区间的地形格点。
        x, y, z, dx, dz, h = stems[:, :6].T
        r = np.hypot(dx, dz)*1.04 + abs(h)*0.18 + 0.222
        x0, x1 = (x-r).min(), (x+r).max()
        z0, z1 = (z-r).min(), (z+r).max()
        lo = np.clip(np.floor(([x0, -z1]-np.array(origin))*scale).astype(int)-1, 0, np.array(grid)-1)
        hi = np.clip(np.ceil(([x1, -z0]-np.array(origin))*scale).astype(int)+1, 0, np.array(grid)-1)
        low = field[lo[1]:hi[1]+1, lo[0]:hi[0]+1].min()
        y0 = min(low, y.min(), (y+h).min()) - 0.302
        y1 = max(y.max(), (y+h).max()) + 0.302
        cell = (int((x0+x1)//128), int((z0+z1)//128))
        chunk = cells.setdefault(cell, bytearray())
        spans.append((cell, len(chunk), n, x0, y0, z0, x1, y1, z1))
        chunk.extend(data[offset:offset+36*n])
        offset += 36*n
    if offset != len(data):
        raise ValueError(f"植被清单要求 {offset} 字节，实际 {len(data)}")
    pages = {}
    keys = {}
    for key, chunk in cells.items():
        digest = sha256(chunk)
        keys[key] = (digest.digest(), len(chunk))
        pages[digest.hexdigest()+".bin"] = bytes(chunk)
    for key, *span in spans:
        out.extend(struct.pack("<32sIII6f", *keys[key], *span))
    return bytes(out), pages
