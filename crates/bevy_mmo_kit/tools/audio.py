"""读取两款游戏 UnityWeb 2/3、SerializedFile 8/9 内嵌的单个 AudioClip，保留原编码。"""
import lzma
import struct
import zlib


def _require(ok, message):
    if not ok:
        raise ValueError(message)


def _end(data, offset):
    end = data.find(b"\0", offset)
    _require(end >= 0, f"偏移 {offset} 的字符串缺少终止符")
    return end + 1


def _unpack(data):
    _require(data.startswith(b"UnityWeb\0"), "缺少 UnityWeb 签名")
    version, = struct.unpack_from(">I", data, 9)
    _require(version in (2, 3), f"不支持的 UnityWeb 版本 {version}")
    pos = _end(data, _end(data, 13))
    _, header, _, levels, packed, size, total = struct.unpack_from(">7I", data, pos)
    directory = struct.unpack_from(">I", data, pos + 28)[0] if version == 3 else None
    _require(levels == 1 and header >= pos + (32 if version == 3 else 28) and packed >= 13, f"UnityWeb 层数 {levels} 或块头 {header} 无效")
    _require(total == len(data) == header + packed, f"UnityWeb 声明 {total} 字节，块末尾 {header+packed}，实际 {len(data)}")
    _require(0 < size <= 256 * 1024**2, f"UnityWeb 音频解压大小 {size} 无效")
    stream = lzma.LZMADecompressor(format=lzma.FORMAT_ALONE, memlimit=128 * 1024**2)
    raw = stream.decompress(data[header:], max_length=size + 1)
    _require(stream.eof and not stream.unused_data and len(raw) == size, f"LZMA 声明 {size} 字节，实际 {len(raw)} 或流未完整结束")
    count, = struct.unpack_from(">I", raw)
    _require(count == 1, f"UnityWeb 需要一个序列化文件，实际 {count}")
    pos = _end(raw, 4)
    start, length = struct.unpack_from(">II", raw, pos)
    if directory is None:
        directory = pos + 8
    _require(pos + 8 <= directory <= start and start + length <= size, f"UnityWeb 文件范围 {start}+{length} 或目录 {directory} 无效")
    return raw[start:start+length]


def _clip(asset):
    metadata, total, version, base = struct.unpack_from(">4I", asset)
    _require(total == len(asset) and 0 < metadata <= total - 16, f"SerializedFile 大小 {total} 或元数据 {metadata} 无效")
    if version == 8:
        # Unity 3.4 的元数据在文件尾，数据偏移为零，对象地址从文件首算起。
        limit = total - metadata
        _require(base == 0 and asset[limit] == 0, "SerializedFile 8 数据起点或字节序无效")
        table = asset[limit+1:]
        first = 16
    elif version == 9:
        _require(asset[16] == 0 and 20 + metadata <= base <= total, "SerializedFile 9 数据起点或字节序无效")
        table = asset[20:20+metadata]
        first, limit = base, total
    else:
        raise ValueError(f"不支持的 SerializedFile 版本 {version}")
    pos = _end(table, 0) + 4
    types, = struct.unpack_from("<I", table, pos)
    pos += 4
    # 旧版类型树按前序存放，每项有两个字符串、五个整数和子节点数。
    for _ in range(types):
        pos += 4
        pending = 1
        while pending:
            pos = _end(table, _end(table, pos)) + 20
            children, = struct.unpack_from("<I", table, pos)
            pos += 4
            pending += children - 1
    wide, count = struct.unpack_from("<II", table, pos)
    pos += 8
    _require(wide == 0 and pos + count * 20 <= len(table), f"对象表宽度标志 {wide} 或数量 {count} 无效")
    result = None
    for _ in range(count):
        key, offset, length, kind, cls, _ = struct.unpack_from("<IIIIHH", table, pos)
        pos += 20
        start = base + offset
        _require(first <= start and start + length <= limit, f"对象 {key} 范围 {start}+{length} 越界")
        if cls == 83:
            _require(kind == 83 and result is None, f"AudioClip 类型或数量不符，对象 {key}")
            result = asset[start:start+length]
    _require(result is not None, "缺少 AudioClip 对象")
    return result


_reverse = bytes(int(f"{b:08b}"[::-1], 2) for b in range(256))


def _ogg(data):
    # Ogg 页校验使用非反射 CRC32，初值和末异或均为零。
    pos = 0
    while pos < len(data):
        _require(data[pos:pos+5] == b"OggS\0" and pos + 27 <= len(data), f"Ogg 页头 {pos} 无效")
        header = pos + 27 + data[pos+26]
        end = header + sum(data[pos+27:header])
        _require(end <= len(data), f"Ogg 页 {pos} 在 {end} 截断")
        page = data[pos:pos+22] + bytes(4) + data[pos+26:end]
        crc = zlib.crc32(page.translate(_reverse), 0xffffffff) ^ 0xffffffff
        _require(crc.to_bytes(4, "big").translate(_reverse) == data[pos+22:pos+26], f"Ogg 页 {pos} CRC 校验失败")
        flags = data[pos+5]
        pos = end
    _require(pos and flags & 4, "Ogg 丢失最后一页")


def checked_payload(codec: int, raw: bytes) -> bytes:
    """场景内嵌和独立 AudioClip 共用的原编码检查。"""
    if codec == 14:
        _ogg(raw)
    elif codec == 20:
        _require(raw[:4] == b"RIFF" and raw[8:12] == b"WAVE"
                 and int.from_bytes(raw[4:8], "little") + 8 == len(raw), "WAVE 头或长度无效")
        pos = 12
        have_fmt = have_data = False
        while pos < len(raw):
            _require(pos + 8 <= len(raw), f"WAVE 块头 {pos} 截断")
            name, length = struct.unpack_from("<4sI", raw, pos)
            pos += 8 + length + length % 2
            _require(pos <= len(raw), f"WAVE 块 {name!r} 越界")
            have_fmt |= name == b"fmt " and length >= 16
            have_data |= name == b"data" and length > 0
        _require(have_fmt and have_data, "WAVE 缺少格式或采样数据")
    else:
        raise ValueError(f"未识别的 AudioClip 编码 {codec}")
    return raw


def extract(data: bytes) -> bytes:
    """原样返回单个 AudioClip 的有效载荷，不含 Unity 的四字节对齐填充。"""
    try:
        clip = _clip(_unpack(data))
        length, = struct.unpack_from("<I", clip)
        pos = 4 + ((length + 3) & ~3)
        _, codec, _, storage, size = struct.unpack_from("<5I", clip, pos)
        pos += 20
        _require(storage == 1 and size and pos + ((size + 3) & ~3) == len(clip),
                 f"AudioClip 存储 {storage}，载荷 {pos}+{size}，对象大小 {len(clip)}")
        raw = clip[pos:pos+size]
        return checked_payload(codec, raw)
    except (struct.error, lzma.LZMAError) as exc:
        raise ValueError(f"UnityWeb 音频容器损坏：{exc}") from exc
