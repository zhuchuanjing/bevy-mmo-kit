#!/usr/bin/env python3
"""检查 Cargo 和浏览器实际读取的 Wasm 文件。逐节计数，不把数据段误作字符串表。"""
from collections import Counter
import re

from .wasm_strip import uleb


def name(data, pos):
    size, pos = uleb(data, pos)
    return data[pos:pos + size].decode("utf-8"), pos + size


def sections(data):
    if data[:8] != b"\0asm\x01\0\0\0":
        raise ValueError("需要 Wasm 1 模块")
    pos = 8
    while pos < len(data):
        start = pos
        sid = data[pos]
        size, pos = uleb(data, pos + 1)
        end = pos + size
        if end > len(data):
            raise ValueError(f"段 {sid} 越界 {end} / {len(data)}")
        label = str(sid)
        if sid == 0:
            label, pos = name(data, pos)
        yield sid, label, pos, end, end - start
        pos = end


def function_names(data, pos, end):
    while pos < end:
        kind = data[pos]
        size, pos = uleb(data, pos + 1)
        stop = pos + size
        if stop > end:
            raise ValueError("name 子段越界")
        if kind == 1:
            count, pos = uleb(data, pos)
            for _ in range(count):
                index, pos = uleb(data, pos)
                symbol, pos = name(data, pos)
                yield index, symbol
        pos = stop


def report(path, *, forbidden=()):
    data = path.read_bytes()
    sizes = Counter({"header": 8})
    functions = {}
    code = None
    imported = 0
    for sid, label, start, end, length in sections(data):
        sizes[{10: "code", 11: "data"}.get(sid, label)] += length
        if sid == 0 and label == "name":
            functions.update(function_names(data, start, end))
        elif sid == 2:
            count, pos = uleb(data, start)
            for _ in range(count):
                _, pos = name(data, pos)
                _, pos = name(data, pos)
                kind = data[pos]
                pos += 1
                if kind == 0:
                    _, pos = uleb(data, pos)
                    imported += 1
                elif kind == 2:
                    # AudioWorklet 导入共享线性内存。内存类型描述不占用函数索引。
                    flags, pos = uleb(data, pos)
                    if flags & ~7:
                        raise ValueError(f"{path} 内存导入标记无效 {flags}")
                    _, pos = uleb(data, pos)
                    if flags & 1:
                        _, pos = uleb(data, pos)
                else:
                    raise ValueError(f"{path} 出现未支持的导入类型 {kind}，无法确定函数索引")
        elif sid == 10:
            code = start
    print(f"{path} 共 {len(data):,} 字节")
    print("  " + "  ".join(f"{k} {v:,}" for k, v in sizes.most_common() if v > 16384))
    assert sum(sizes.values()) == len(data)
    for tag in forbidden:
        if tag in data:
            raise ValueError(f"{path} 含禁止的入口、模块或资源 {tag!r}")
    if functions and code is not None:
        total = Counter()
        count, pos = uleb(data, code)
        for i in range(imported, imported + count):
            length, pos = uleb(data, pos)
            symbol = functions.get(i, "")
            # Rust v0 首个 crate 为定义位置，泛型中的引用不重复计数。
            found = re.search(r"C(?:s[0-9a-zA-Z]+_)?(\d+)([a-zA-Z_][a-zA-Z_0-9]*)", symbol) if symbol.startswith("_R") else None
            key = found[2][:int(found[1])] if found else symbol.partition("::")[0] if "::" in symbol else "其他"
            total[key] += length
            pos += length
        print(f"  {count:,} 个函数，按定义位置估算函数体字节数")
        for key, length in total.most_common(15):
            print(f"  {key[:45]:<45} {length:>12,}")
    return sizes
