"""BGP1。半米格按 64 米分发，全图寻路只读四位索引，机关覆盖的 4 米小区保留完整原值。"""
from hashlib import sha256
import struct

MAGIC = b"\xff"*4 + b"BGP1"
HEADER = struct.Struct("<8siHH")
PAGE = 128
FULL = 1 << 31


def build(raw, dynamic=()):
    ident, w, h = struct.unpack_from("<iHH", raw)
    nx, nz = w * 2, h * 2
    if not (0 < w <= 4096 and 0 < h <= 4096 and len(raw) == 8 + nx*nz):
        raise ValueError(f"地图 {ident} 尺寸 {w}×{h} 与阻挡长度 {len(raw)} 不符")
    gates = set()
    for i in dynamic:
        if not 0 <= i < nx*nz:
            raise ValueError(f"地图 {ident} 机关半米格 {i} 越界")
        x, z = divmod(i, nz)
        gates.add((x//8, z//8))
    data = raw[8:]
    header = bytearray(HEADER.pack(MAGIC, ident, w, h))
    pages = {}
    # 边缘补不可通行格，页内为 x * 128 + z，页长固定，重复内容只下载一次。
    for x in range(0, nx, PAGE):
        for z in range(0, nz, PAGE):
            width = min(PAGE, nz-z)
            blob = b"".join(data[i*nz+z:i*nz+z+width].ljust(PAGE, b"\0") for i in range(x, min(x+PAGE,nx))).ljust(PAGE*PAGE,b"\0")
            if blob.count(blob[0]) == len(blob):
                header.extend(bytes([blob[0]]) + bytes(31))
            else:
                digest = sha256(blob).digest()
                if not any(digest[1:]):
                    raise ValueError("阻挡页摘要与常量编码冲突")
                header.extend(digest)
                pages[digest.hex()+".bin"] = blob
    offsets = bytearray()
    palette = bytearray()
    patterns = {}
    low = bytes(i & 15 for i in range(256))
    for x in range(0,nx,8):
        for z in range(0,nz,8):
            width = min(8,nz-z)
            tile = b"".join(data[i*nz+z:i*nz+z+width].ljust(8,b"\0") for i in range(x,min(x+8,nx))).ljust(64,b"\0")
            if (x//8,z//8) in gates:
                code = FULL | len(palette)
                palette.extend(tile)
            else:
                tile = tile.translate(low)
                if tile.count(tile[0]) == 64:
                    code = tile[0]
                else:
                    if tile not in patterns:
                        patterns[tile] = 16 + len(palette)
                        palette.extend(a | (b << 4) for a,b in zip(tile[::2],tile[1::2]))
                    code = patterns[tile]
            offsets.extend(struct.pack("<I", code))
    return bytes(header + offsets + palette), pages


def packed_grid(source, cache, dest, dynamic=()):
    """按原件、机关作用范围和编码器版本缓存。目录与各独立页均校验原始摘要。"""
    from pathlib import Path
    from .map_geometry import _write

    raw = source.read_bytes()
    dynamic = sorted(set(dynamic))
    key = sha256(Path(__file__).read_bytes())
    key.update(sha256(raw).digest())
    key.update(struct.pack(f"<{len(dynamic)}I", *dynamic))
    base = cache / key.hexdigest()
    index, stamp = base / "blocking.bin", base / "sha256"
    if index.is_file() and stamp.is_file():
        data = index.read_bytes()
        if sha256(data).digest() == stamp.read_bytes():
            _, _, w, h = HEADER.unpack_from(data)
            count = ((2 * w + PAGE - 1) // PAGE) * ((2 * h + PAGE - 1) // PAGE)
            files = {}
            for i in range(HEADER.size, HEADER.size + 32 * count, 32):
                digest = data[i:i + 32]
                if not any(digest[1:]):
                    continue
                name = digest.hex() + ".bin"
                if name in files:
                    continue
                path = dest / name
                if not path.is_file() or sha256(path.read_bytes()).digest() != digest:
                    break
                files[name] = path
            else:
                return index, files
    try:
        data, pages = build(raw, dynamic)
    except ValueError as error:
        raise ValueError(f"{source} 的通行分区无效，{error}") from error
    base.mkdir(parents=True, exist_ok=True)
    dest.mkdir(parents=True, exist_ok=True)
    for name, body in pages.items():
        path = dest / name
        if not path.is_file() or path.read_bytes() != body:
            _write(path, body)
    _write(index, data)
    _write(stamp, sha256(data).digest())
    return index, {name: dest / name for name in pages}
