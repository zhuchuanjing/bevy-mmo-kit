"""离线按 64 米划分原始墙面与支撑面，保留四米桶的精确命中顺序。"""
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
import struct

from . import map_geometry as geom

WALL_INDEX = b"\xff" * 4 + b"CPX1"
SUPPORT_INDEX = b"\xff" * 4 + b"CSX1"
BODY = b"\xff" * 4 + b"CPB1"
HEADER = struct.Struct("<8sHHI32s")
ENTRY = struct.Struct("<HHI32s")
BUCKET = struct.Struct("<hhII")
TILE = struct.Struct("<hhQB")
SPAN = struct.Struct("<IBBB")


def _support_tiles(support, height):
    # 预排 SRF1 段在每个四米桶内的入口和覆盖位，客户端无需逐格查找所属桶。
    _, _, triangles, levels = geom.HEADER.unpack_from(support)
    pos = geom.HEADER.size + triangles * 36 + levels * 4
    tiles = defaultdict(list)
    while pos < len(support):
        first, _, _, code = geom.RUN.unpack_from(support, pos)
        count = code & 63
        skip = 0
        while skip < count:
            x, y = divmod(first + skip, height)
            start = x % 8 * 8 + y % 8
            length = min(count - skip, 8 - y % 8, height - y)
            tiles[x // 8, -1 - y // 8].append((pos, start, length, skip))
            skip += length
        pos += geom.RUN.size + (count * 2 if code < 64 else 2)
    out = bytearray()
    for (x, y), parts in sorted(tiles.items()):
        mask = sum(((1 << n) - 1) << start for _, start, n, _ in parts)
        out.extend(TILE.pack(x, y, mask, len(parts)))
        for span in parts:
            out.extend(SPAN.pack(*span))
    return out


def build(walls: bytes, surfaces: bytes, grid, removed=(b"", b"")):
    """输入未修改的 36/44 字节记录、半米格宽高、机关移除两段。返回两份目录和摘要寻址页。"""
    w, h = grid
    wal = geom.walls(walls, grid, removed[0])
    if len(surfaces) % 44 or len(removed[1]) % 44:
        raise ValueError(f"支撑面长度 {len(surfaces)}，机关长度 {len(removed[1])}")
    wall_pages = defaultdict(list)
    pos = HEADER.size
    while pos < len(wal):
        u, v, vertices, indices = BUCKET.unpack_from(wal, pos)
        end = pos + BUCKET.size + 12 * vertices + indices
        # X 等于地图宽度和 Z 等于零的外沿桶也归入邻近页。
        coord = min(u // 16, (w - 1) // 128), max(0, -1 - v) // 16
        wall_pages[coord].append(wal[pos:end])
        pos = end

    supports = defaultdict(bytearray)
    take = {r for r, in struct.iter_unpack("<44s", removed[1])}
    if len(take) * 44 != len(removed[1]):
        raise ValueError("机关移除支撑面重复")
    seen = set()
    for cell, row in enumerate(struct.iter_unpack("<44s", surfaces)):
        record = row[0]
        address, = struct.unpack_from("<I", record)
        if address >= w * h or address in seen:
            raise ValueError(f"第 {cell} 条支撑格 {address} 重复或越界")
        seen.add(address)
        if record in take:
            take.remove(record)
        else:
            x, y = divmod(address, h)
            supports[x // 128, y // 128].extend(record)
    if take:
        raise ValueError("支撑面与机关移除记录不符")

    locations = sorted(wall_pages.keys() | supports.keys())
    index = bytearray(HEADER.pack(WALL_INDEX, w, h, len(locations), sha256(removed[0]).digest()))
    pages = {}
    for key in locations:
        buckets = wall_pages[key]
        wall = HEADER.pack(geom.WALL, w, h, len(buckets), sha256(removed[0]).digest()) + b"".join(buckets)
        support = geom.supports(supports[key], w * h)
        body = struct.pack("<8sHHII", BODY, *key, len(wall), len(support))
        body += wall + support + _support_tiles(support, h)
        digest = sha256(body)
        index.extend(ENTRY.pack(*key, len(body), digest.digest()))
        pages[digest.hexdigest() + ".bin"] = body
    stamp = SUPPORT_INDEX + sha256(removed[1]).digest() + sha256(index).digest()
    return bytes(index), stamp, pages


def packed_pages(folder: Path, cache: Path, dest: Path, grid, removed=(b"", b"")):
    """目录和页均按内容校验，缺页或缓存不完整时从原件重新生成。"""
    raw = [(folder / name).read_bytes() for name in ("walls.bin", "surfaces.bin")]
    key = sha256(Path(__file__).read_bytes())
    key.update(Path(geom.__file__).read_bytes())
    key.update(struct.pack("<II", *grid))
    for data in (*raw, *removed):
        key.update(sha256(data).digest())
    base = cache / key.hexdigest()
    wall_path, support_path, stamp = (base / n for n in ("walls.bin", "surfaces.bin", "sha256"))
    if wall_path.is_file() and support_path.is_file() and stamp.is_file():
        index = wall_path.read_bytes()
        if sha256(index + support_path.read_bytes()).digest() == stamp.read_bytes():
            result = {}
            for _, _, size, digest in ENTRY.iter_unpack(index[HEADER.size:]):
                name = digest.hex() + ".bin"
                page = dest / name
                if not page.is_file() or page.stat().st_size != size or sha256(page.read_bytes()).digest() != digest:
                    break
                result[name] = page
            else:
                return wall_path, support_path, result
    try:
        index, proof, pages = build(*raw, grid, removed)
    except ValueError as error:
        raise ValueError(f"{folder} 的碰撞分区无效，{error}") from error
    base.mkdir(parents=True, exist_ok=True)
    dest.mkdir(parents=True, exist_ok=True)
    for name, data in pages.items():
        geom._write(dest / name, data)
    geom._write(wall_path, index)
    geom._write(support_path, proof)
    geom._write(stamp, sha256(index + proof).digest())
    return wall_path, support_path, {name: dest / name for name in pages}
