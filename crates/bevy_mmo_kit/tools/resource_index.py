"""Versioned little-endian resource index. File ordinal is part of the web batch ABI."""
import re
import struct
import zlib

import msgpack


def _uints(values):
    values = list(values)
    if any(type(v) is not int or not 0 <= v <= 0xffffffff for v in values):
        raise ValueError("index requires unsigned 32-bit integers")
    return struct.pack(f"<{len(values)}I", *values)


def _ids(values, count):
    # A file's byte size stays u32, regardless of the cardinality of the ID column.
    values = list(values)
    code = "H" if count <= 65536 else "I"
    return struct.pack(f"<{len(values)}{code}", *values)


def _names(names):
    offsets = [0]
    raw = bytearray()
    patterns = {}
    for name in names:
        if not isinstance(name, str) or not name or "\0" in name:
            raise ValueError("invalid resource name")
        # 0xff cannot start a UTF-8 name. Store long content addresses without
        # duplicating their path prefix, extension, or hex representation.
        match = re.fullmatch(r"(.*?/|)([0-9a-f]{64})(\.[^/]*)?", name)
        pattern = (match[1], match[3] or "") if match else None
        if pattern and (pattern in patterns or len(patterns) < 256):
            raw.extend((255, patterns.setdefault(pattern, len(patterns))))
            raw.extend(bytes.fromhex(match[2]))
        else:
            raw.extend(name.encode())
        offsets.append(len(raw))
    # Keep the original file order for batch references, separate from the JS search order.
    order = sorted(range(len(names)), key=lambda i: names[i].encode("utf-16-be"))
    return [_uints(offsets), bytes(raw), _ids(order, len(names)), list(patterns)]


def encode_index(source, *, low, compressed=None, batches=None):
    """Write a compact ID table. Host-specific fields must be removed by the caller."""
    meta = source.copy()
    files = meta.pop("files")
    sizes = dict(files)
    if len(sizes) != len(files):
        raise ValueError("duplicate file")
    paths = dict.fromkeys(sizes)
    overrides = meta.pop("resource_overrides", {})
    paths.update(dict.fromkeys(overrides))
    paths.update(dict.fromkeys(compressed or ()))
    paths.update(dict.fromkeys(name for name, _ in batches or ()))
    ids = {k: i for i, k in enumerate(paths)}
    stages = meta.pop("stages")
    starts, members = [0], []
    for tag, rows in stages.items():
        for key, size in rows:
            if key not in sizes or sizes[key] != size or type(size) is not int:
                raise ValueError(f"{tag}: stage disagrees with file {key}")
            members.append(ids[key])
        starts.append(len(members))
    for name, groups in meta.get("web_batches", {}).items():
        for group in groups:
            if not group or any(type(i) is not int or not 0 <= i < len(files) for i in group):
                raise ValueError(f"{name}: invalid batch member")

    # A positive code appends the path to the base, a negative one names a full override.
    bases = {}
    codes = [0] * len(ids)
    for key, value in overrides.items():
        if not isinstance(value, str) or not value:
            raise ValueError(f"{key}: invalid override")
        prefix = value.endswith(key)
        address = value[:-len(key)] if prefix else value
        code = bases.setdefault(address, len(bases) + 1)
        codes[ids[key]] = code if prefix else -code

    packed = None
    if compressed is not None:
        offsets, hashes, lengths, original = [0] * len(ids), bytearray(), [], []
        for key, row in compressed.items():
            if (len(row) not in (2, 3) or not re.fullmatch("[0-9a-f]{32}", row[0])
                    or row[1] <= 0 or (len(row) == 3 and row[2] <= 0)):
                raise ValueError(f"{key}: invalid compressed record")
            lengths.append(row[1])
            original.append(row[2] if len(row) == 3 else 0)
            offsets[ids[key]] = len(lengths)
            hashes.extend(bytes.fromhex(row[0]))
        packed = [_uints(offsets), bytes(hashes), _uints(lengths), _uints(original)]

    pages = None
    if batches is not None:
        labels, index, keys, offsets, lengths = [], [0], [], [], []
        for name, rows in batches:
            if not rows:
                raise ValueError(f"{name}: empty batch")
            labels.append(ids[name])
            for key, offset, size in rows:
                if key not in sizes or size <= 0 or offset < 0 or offset + size > sizes[key]:
                    raise ValueError(f"{key}: invalid file slice")
                keys.append(ids[key])
                offsets.append(offset)
                lengths.append(size)
            index.append(len(keys))
        pages = [_ids(labels, len(ids)), _uints(index), _ids(keys, len(sizes)),
                 _uints(offsets), _uints(lengths)]

    if (compressed is None) != (batches is None):
        raise ValueError("compressed and batch tables must be provided together")
    body = msgpack.packb([meta, _names(list(paths)), _uints(sizes.values()),
                         _names(list(stages)), _uints(starts), _ids(members, len(files)),
                         list(bases), _uints(c & 0xffffffff for c in codes), packed, pages], use_bin_type=True)
    flags = int(low) | (2 if packed is not None else 0) | (4 if pages is not None else 0)
    return struct.pack("<4sHHII", b"RIDX", 1, flags, len(body), zlib.crc32(body)) + body


def install_tables(manifest, tables):
    """替换制包中间表。逻辑名和顺序不变，传输地址和各阶段长度同时更新。"""
    files = dict(manifest["files"])
    if len(files) != len(manifest["files"]):
        raise ValueError("文件表有重名")
    if manifest.get("runtime_tables") or any(key not in files for key in tables):
        raise ValueError("运行表重复安装或引用了未知文件")
    for rows in manifest["stages"].values():
        if any(files.get(k) != n for k, n in rows):
            raise ValueError("原始阶段长度错误")
    overrides = manifest.setdefault("resource_overrides", {})
    for name, (address, size) in tables.items():
        if not address or not 0 < size <= 0xffffffff:
            raise ValueError(f"{name} 运行表地址或长度无效")
        overrides[name] = address
        files[name] = size
    manifest["files"] = [[key, size] for key, size in files.items()]
    manifest["stages"] = {tag: [[key, files[key]] for key, _ in rows]
                          for tag, rows in manifest["stages"].items()}
    manifest["runtime_tables"] = 1
