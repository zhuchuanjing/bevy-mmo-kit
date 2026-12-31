"""静态地物按空间分块。MSP2 额外保留精确遮挡包围盒，独占拓扑和坐标随几何页到达。"""
from hashlib import sha256
import struct

import numpy as np

from .scenery_bin import HEADER_SIZE, STRIDE_FLOAT, STRIDE_QUANTIZED, FLAG_INDEX16, V2_VERTEX_SIZE, V2_HEADER_SIZE


def build(batches, data, *, compact=True, lod=None, inline=None):
    """返回主索引和按内容寻址的分块。原批次次序、材质、三角形和机关编号不变。"""
    faces, templates, transforms = {}, {}, {}
    records = []
    # inline 指定在首屏前需要原三角面的批次，如烘焙屋檐。未指定时仍生成 MSP1。
    if inline is not None and len(inline) != len(batches):
        raise ValueError("常驻几何标记与批次不符")
    extents, uses = {}, {}
    offset = 0
    for i, b in enumerate(batches):
        n, count = b["vertices"], b["indices"]
        stride, flags = struct.unpack_from("<II", data, offset)
        if stride not in (STRIDE_QUANTIZED, STRIDE_FLOAT, V2_VERTEX_SIZE) or count % 3 or min(n, count) < 0:
            raise ValueError(f"地物 {i} 步长 {stride} 顶点 {n} 索引 {count}")
        old = stride == V2_VERTEX_SIZE
        start = offset + (V2_HEADER_SIZE if old else HEADER_SIZE)
        head = data[offset:start]
        rows = np.frombuffer(data, "u1", n*stride, start).reshape(n, stride)
        ids = np.frombuffer(data, "<u2" if not old and flags & FLAG_INDEX16 else "<u4", count, start+rows.nbytes)
        end = start + rows.nbytes + ids.nbytes
        if count and ids.max() >= n:
            raise ValueError(f"地物 {i} 索引 {ids.max()} 越界，顶点 {n}")
        if b.get("mode", "opaque") not in ("opaque", "mask") or b.get("gate") is not None or b.get("moving_gate") is not None:
            records.append((None, data[offset:end]))
            offset = end
            continue
        offset = end
        if not n:
            raise ValueError(f"静态地物 {i} 缺少顶点")
        if compact and count:
            used = np.zeros(n, bool)
            used[ids] = True
            if not used.all():
                rows = rows[used]
                ids = (used.cumsum()[ids] - 1).astype(ids.dtype)
        width = 6 if stride == STRIDE_QUANTIZED else 12
        xyz = rows[:, :width].copy()
        if stride == STRIDE_QUANTIZED:
            origin = np.frombuffer(head, "<f4", 3, 8)
            p = origin + xyz.view("<u2").astype("f4") * np.frombuffer(head, "<f4", 1, 20)[0]
        else:
            p = xyz.view("<f4")
        if not np.isfinite(p).all():
            raise ValueError(f"地物 {i} 坐标非有限值")
        if lod is not None:
            lod.model(i, p, ids)
        lo, hi = p.min(axis=0), p.max(axis=0)
        cell = (int((lo[0]+hi[0])//128), int((lo[2]+hi[2])//128))
        face = faces.setdefault(ids.tobytes(), len(faces))
        uses[face] = uses.get(face, 0) + 1
        if inline is not None and not inline[i] and count:
            extents[i] = (cell, (*lo, *hi))
        # 同一模板可以使用不同的光照图集偏移。解码参数仍逐实例保存。
        attrs = rows[:, width:].tobytes()
        template = templates.setdefault(attrs, [cell, len(templates)])
        if template[0] != cell:
            template[0] = None
        # 只有纯平移且能逐位还原的网格才交给标准 GPU 实例化。风动材质由运行时排除。
        local = p - p[0]
        group = None
        if np.array_equal(local+p[0], p):
            key = (face, template[1], head[8:] if old else head[24:], local.tobytes())
            group = transforms.setdefault(key, [len(transforms)+1, 0])
            group[1] += 1
        records.append((template, (head, len(rows), face, group, xyz.tobytes())))
    if offset != len(data):
        raise ValueError(f"地物读取 {offset}，实际 {len(data)}")
    chunks, current = [], {}
    local_pages = set()
    for attrs, template in templates.items():
        # 跨格模板集中存放，限制一次附带的无关数据。单个模型始终完整读取。
        cell = template[0]
        if cell not in current or len(chunks[current[cell]]) + len(attrs) > 256*1024:
            current[cell] = len(chunks)
            chunks.append(bytearray())
        page = current[cell]
        if cell is not None:
            local_pages.add(page)
        template[:] = [page, len(chunks[page])]
        chunks[page].extend(attrs)
    footer, pages = lod.finish(records, chunks) if lod is not None else (b"", {})
    # 只移动独占索引。重复拓扑保留一份，使客户端无需下载顶点即可判定实例候选。
    geometry, moved = {}, set()
    if inline is not None:
        spatial = {}
        indices = list(faces)
        for i, (cell, bounds) in extents.items():
            head, n, face, group, xyz = records[i][1]
            if group and group[1] > 1:
                continue
            payload = xyz
            if uses[face] == 1:
                payload += indices[face]
                moved.add(face)
            # 优先共用同一空间格的属性请求。跨格模板不能顺带载入其它格的顶点。
            page = records[i][0][0]
            if page not in local_pages or len(chunks[page]) + len(payload) > 256*1024:
                if cell not in spatial or len(chunks[spatial[cell]]) + len(payload) > 256*1024:
                    spatial[cell] = len(chunks)
                    chunks.append(bytearray())
                page = spatial[cell]
            geometry[i] = struct.pack("<II6f", page, len(chunks[page]), *bounds)
            chunks[page].extend(payload)
    magic = b"MSP1" if inline is None else b"MSP2"
    core = bytearray(struct.pack("<4sIII", magic, len(records), len(chunks), len(faces)))
    for chunk in chunks:
        digest = sha256(chunk)
        core.extend(struct.pack("<32sI", digest.digest(), len(chunk)))
        pages[digest.hexdigest()+".bin"] = bytes(chunk)
    for index, face in enumerate(faces):
        if index in moved:
            face = b""
        core.extend(struct.pack("<I", len(face)))
        core.extend(face)
    for i, (template, item) in enumerate(records):
        if template is None:
            core.extend(struct.pack("<I", 0))
            core.extend(item)
        else:
            head, n, face, group, xyz = item
            core.extend(struct.pack("<5I", n, face, *template, group[0] if group and group[1]>1 else 0))
            core.extend(head)
            if inline is None:
                core.extend(xyz)
            elif i in geometry:
                core.extend(geometry[i])
            else:
                core.extend(struct.pack("<I", 0xffffffff))
                core.extend(xyz)
    core.extend(footer)
    return bytes(core), pages
