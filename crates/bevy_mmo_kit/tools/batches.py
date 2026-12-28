"""按使用阶段和资源类型分包，清单引用原文件表的下标。"""
from collections import defaultdict
import hashlib

LIMIT = 4 * 1024 * 1024


def chunks(entries, read, limit=LIMIT):
    if limit <= 0:
        raise ValueError(f"分包上限必须为正，实际 {limit}")
    body = bytearray()
    parts = []
    for key, size in entries:
        data = read(key)
        if len(data) != size or size <= 0:
            raise ValueError(f"{key} 实际长度 {len(data)}，清单长度 {size}")
        if body and len(body) + size > limit:
            yield body, parts
            body, parts = bytearray(), []
        for start in range(0, size, limit):
            chunk = data[start:start + limit]
            body.extend(chunk)
            parts.append([key, start, len(chunk)])
            if size >= limit:
                yield body, parts
                body, parts = bytearray(), []
    if body:
        yield body, parts


def web_batches(manifest, read, save, *, stage, group, limit=LIMIT):
    """stage(tag) 选择可合并的阶段。group(key) 返回同类分组键，None 表示独立下载。"""
    # 同一文件可能跨地图、跨阶段复用。仅合并使用范围完全一致的小文件。
    sizes = dict(manifest["files"])
    indices = {key: idx for idx, (key, _) in enumerate(manifest["files"])}
    scopes = defaultdict(set)
    for tag, entries in manifest["stages"].items():
        if not stage(tag):
            continue
        for key, size in entries:
            if not size or size >= limit:
                continue
            if sizes.get(key) != size:
                raise ValueError(f"{key} 阶段长度 {size}，清单长度 {sizes.get(key)}")
            scopes[key].add(tag)
    groups = defaultdict(list)
    for key, tags in scopes.items():
        kind = group(key)
        if kind is not None:
            groups[kind, frozenset(tags)].append((key, sizes[key]))
    batches = {}
    for entries in groups.values():
        if len(entries) < 2:
            continue
        for data, parts in chunks(entries, read, limit):
            if len(parts) < 2:
                continue
            name = "batches/" + hashlib.sha256(data).hexdigest() + ".bin"
            if name not in batches:
                save(name, data)
            batches.setdefault(name, []).append([indices[key] for key, _, _ in parts])
    manifest["web_batches"] = batches
