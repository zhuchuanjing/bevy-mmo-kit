"""RDT1 运行表。保留输入顺序、整数范围与二进制浮点值，不持有 JSON 正文。"""
from collections import Counter
import json
import math
from pathlib import Path
import struct
import zlib


def _unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("运行表中有重复的字段名")
    return result


def _number(raw):
    return -0.0 if raw == "-0" else int(raw)


def encode_json(raw):
    return encode(json.loads(raw, object_pairs_hook=_unique, parse_int=_number))


def encode(root):
    """每文件独立的字段布局与字符串池，场景卸载时无跨文件引用。"""
    strings, layouts = Counter(), Counter()

    def scan(value, depth):
        if depth >= 96 and isinstance(value, (dict, list)):
            raise ValueError("运行表嵌套超过 96 层")
        if isinstance(value, dict):
            layouts[tuple(value)] += 1
            for child in value.values():
                scan(child, depth + 1)
        elif isinstance(value, list):
            for child in value:
                scan(child, depth + 1)
        elif isinstance(value, str):
            strings[value] += 1

    scan(root, 0)
    shapes = {keys: i for i, keys in enumerate(k for k, n in layouts.most_common() if k and n > 1)}
    pool = {s: i for i, s in enumerate(k for k, n in strings.most_common() if n > 1 and len(k) > 2)}
    out = bytearray()

    def size(n):
        if n < 0xfd:
            out.append(n)
        elif n <= 65535:
            out.extend(struct.pack("<BH", 253, n))
        else:
            out.extend(struct.pack("<BI", 254, n))

    def text(s):
        data = s.encode("utf8")
        size(len(data))
        out.extend(data)

    size(len(pool))
    for item in pool:
        text(item)
    size(len(shapes))
    for keys in shapes:
        size(len(keys))
        for key in keys:
            text(key)

    def write(value):
        if value is None:
            out.append(0)
        elif isinstance(value, bool):
            out.append(1 + value)
        elif isinstance(value, int):
            if 0 <= value < 128:
                out.append(128 + value)
            elif 0 <= value <= 65535:
                out.extend(struct.pack("<BH", 3, value))
            elif 0 <= value <= 0xffffffff:
                out.extend(struct.pack("<BI", 4, value))
            elif value >= 0:
                out.extend(struct.pack("<BQ", 5, value))
            elif value >= -128:
                out.extend(struct.pack("<Bb", 6, value))
            elif value >= -32768:
                out.extend(struct.pack("<Bh", 29, value))
            elif value >= -2147483648:
                out.extend(struct.pack("<Bi", 30, value))
            else:
                out.extend(struct.pack("<Bq", 7, value))
        elif isinstance(value, float):
            if not math.isfinite(value):
                raise ValueError("运行表不允许非有限数值")
            if value in (0., 1.) and math.copysign(1, value) == 1:
                out.append(8 + int(value))
            elif abs(value) <= 3.4028234663852886e38 and struct.unpack("<f", struct.pack("<f", value))[0] == value:
                out.extend(struct.pack("<Bf", 10, value))
            else:
                # 短小数按十进制定点存放，仅在解码能逐位还原 f64 时使用。
                for n in range(1, 13):
                    scale = 10 ** n
                    if not -2147483648 <= value * scale < 2147483647:
                        break
                    integer = round(value * scale)
                    if integer / scale == value:
                        out.extend(struct.pack("<Bi", 16 + n, integer))
                        return
                out.extend(struct.pack("<Bd", 11, value))
        elif isinstance(value, str):
            if value in pool:
                out.append(12)
                size(pool[value])
            else:
                out.append(13)
                text(value)
        elif isinstance(value, list):
            if len(value) < 32:
                out.append(32 + len(value))
            else:
                out.append(14)
                size(len(value))
            for item in value:
                write(item)
        elif isinstance(value, dict):
            index = shapes.get(tuple(value))
            if index is None:
                out.append(15)
                size(len(value))
                for key, item in value.items():
                    text(key)
                    write(item)
            else:
                if index < 64:
                    out.append(64 + index)
                else:
                    out.append(16)
                    size(index)
                for item in value.values():
                    write(item)
        else:
            raise TypeError(type(value))

    write(root)
    return struct.pack("<4sII", b"RDT1", len(out), zlib.crc32(out)) + out


if __name__ == "__main__":
    import sys
    for arg in sys.argv[1:]:
        path = Path(arg)
        path.with_suffix(".rdt").write_bytes(encode_json(path.read_bytes()))
