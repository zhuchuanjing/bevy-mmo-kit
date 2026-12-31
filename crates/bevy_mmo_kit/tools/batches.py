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


def digest_batches(hashes, read, save, *, group, limit=LIMIT):
    """按摘要复用多路径文件，返回独立网页入口可直接加载的分包索引。"""
    keys, entries = {}, []
    for key, digest in hashes.items():
        data = read(key)
        actual = hashlib.sha256(data).hexdigest()
        if digest != actual or not data:
            raise ValueError(f"{key} 长度 {len(data)}，摘要 {actual}，预期 {digest}")
        if digest not in keys:
            keys[digest] = key
            entries.append([digest, len(data)])

    def checked(digest):
        data = read(keys[digest])
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"{keys[digest]} 打包时内容已变更，预期 {digest}")
        return data

    manifest = {"files": entries, "stages": {"all": entries}}
    web_batches(manifest, checked, save, stage=lambda _: True,
                group=lambda digest: group(keys[digest]), limit=limit)
    packed = {i for lists in manifest["web_batches"].values() for row in lists for i in row}
    for i, (digest, _) in enumerate(entries):
        if i not in packed:
            save(f"batches/{digest}.bin", checked(digest))
    del manifest["stages"]
    return manifest


def rebuild_web_batches(manifest, changed, read, save):
    """保留未变的内容地址。共享相同原始字节的多组文件在转码后可拆分。"""
    files = manifest["files"]
    batches = {}
    for old, groups in manifest["web_batches"].items():
        for ids in groups:
            entries = [files[i] for i in ids]
            if not any(key in changed for key, _ in entries):
                batches.setdefault(old, []).append(ids)
                continue
            offset = 0
            for body, parts in chunks(entries, read):
                if any(start or size != entries[offset + j][1] for j, (_, start, size) in enumerate(parts)):
                    raise ValueError(f"{old} 网页批次不能包含半个文件")
                name = "batches/" + hashlib.sha256(body).hexdigest() + ".bin"
                if name not in batches:
                    save(name, bytes(body), old)
                batches.setdefault(name, []).append(ids[offset:offset + len(parts)])
                offset += len(parts)
    manifest["web_batches"] = batches

def compress_block(data, quality, budget=None):
    """只在转码后超过原包预算时追加一次离线压缩，不改变解压算法。"""
    import brotli
    block = brotli.compress(data, quality=quality)
    if budget and len(block) > budget:
        block = min(block, brotli.compress(data, quality=10), key=len)
    if brotli.decompress(block) != data:
        raise ValueError("分包压缩校验失败")
    return block
