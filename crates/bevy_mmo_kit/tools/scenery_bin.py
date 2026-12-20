"""场景网格的二进制格式。

每批顶点前有一段批头，紧跟本批顶点与局部索引。顶点含位置、两组 UV 和顶点色。

当前格式批头 80 字节：
    0  u32 顶点步长，20（位置量化）或 26（位置保留 f32）
    4  u32 标志，1 = 位置按 POSITION_STEP 网格量化为 u16，2 = 索引为 u16
    8  f32[3] 位置量化原点（落在网格上）     20 f32 位置步长
   24  f32[4] 两组 UV 的最小值               40 f32[4] 两组 UV 的步长
   56  f32[3] 顶点色最小值                   68 f32[3] 顶点色步长
顶点 20 字节：位置 u16[3]、UV0 u16[2]、UV1 u16[2]、顶点色 u16[3]。
顶点 26 字节：位置 f32[3]，其余同上。

位置在同一份文件里用同一个 2^-9 米网格量化，原点也落在网格上，所以不同批次里
相同的世界坐标量化结果相同，按贴图分批留下的接缝不会裂开。跨度超过 65535 个
网格步长的批次保留 f32 位置。UV 与顶点色按批内最小值和跨度量化，恒定的通道步长为 0。

上一版格式批头 32 字节、顶点 34 字节（位置与两组 UV 都是 f32）、索引恒为 u32，读取端继续支持。
最早的全 f32 格式没有批头，由 convert() 读入后重写。

导出、阻挡网格烘焙和物件打包共用这里的读写，避免各处各写一份格式。
"""

import json
from pathlib import Path

import numpy as np

HEADER_SIZE = 80
STRIDE_QUANTIZED = 20
STRIDE_FLOAT = 26
FLAG_QUANTIZED = 1
FLAG_INDEX16 = 2
# 位置网格步长，2^-9 米。取 2 的幂，量化与还原在 f32 里都是精确运算。
POSITION_STEP = 1.0 / 512.0
LEVELS = 65535
# 量化位置后允许的最大法线偏移。超过它的批次保留 f32 位置，避免细小面片的明暗翻转。
NORMAL_TOLERANCE = 0.2

# 上一版格式：批头 32 字节，顶点 34 字节。
V2_HEADER_SIZE = 32
V2_VERTEX_SIZE = 34
# 最早的格式：位置、UV、光照 UV 和顶点色都是 f32，每顶点 40 字节，没有批头。
LEGACY_VERTEX_SIZE = 40
LEGACY_FLOATS = 10


def _quantize(values: np.ndarray) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """按批内最小值与跨度量化到 u16，返回 (量化值, 最小值, 步长)。"""
    values = np.asarray(values, dtype="<f8")
    if len(values) == 0:
        return np.zeros((0, values.shape[1]), dtype="<u2"), np.zeros(values.shape[1]), np.zeros(values.shape[1])
    minimum = values.min(axis=0)
    span = values.max(axis=0) - minimum
    safe = np.where(span > 0, span, 1.0)
    levels = np.clip(np.rint((values - minimum) / safe * LEVELS), 0, LEVELS).astype("<u2")
    return levels, minimum, span / LEVELS


def _normals(points: np.ndarray, indices: np.ndarray, count: int) -> np.ndarray:
    """按读取端的绕序算面积加权法线，与 Bevy 的 compute_area_weighted_normals 一致。"""
    tri = np.asarray(indices, dtype=np.intp).reshape(-1, 3)[:, [0, 2, 1]]
    pa, pb, pc = (points[tri[:, corner]] for corner in range(3))
    face_normal = np.cross(pb - pa, pc - pa)
    sums = np.zeros((count, 3), dtype=np.float64)
    for corner in range(3):
        np.add.at(sums, tri[:, corner], face_normal)
    length = np.linalg.norm(sums, axis=1)
    return np.where(length[:, None] > 0, sums / np.maximum(length, 1e-30)[:, None], 0.0)


def encode_batch(vertices: np.ndarray, indices: np.ndarray, normal_tolerance: float | None = NORMAL_TOLERANCE) -> bytes:
    """把一批顶点与索引写成当前格式。

    vertices 是 (顶点数, 10) 的 f32：位置 3、UV 2、光照 UV 2、顶点色 3。
    normal_tolerance 给出时，量化位置会让任一顶点法线偏移超过它的批次保留 f32 位置。
    """
    vertices = np.ascontiguousarray(vertices, dtype="<f4")
    if vertices.ndim != 2 or vertices.shape[1] != LEGACY_FLOATS:
        raise ValueError(f"顶点数组应为 (n, {LEGACY_FLOATS})，实际 {vertices.shape}")
    indices = np.ascontiguousarray(indices).reshape(-1)
    count = len(vertices)
    points = vertices[:, :7].astype("<f8")
    if count:
        origin = np.floor(points[:, :3].min(axis=0) / POSITION_STEP) * POSITION_STEP
        grid = np.rint((points[:, :3] - origin) / POSITION_STEP)
        quantized = bool(grid.min() >= 0 and grid.max() <= LEVELS)
        if quantized and normal_tolerance is not None and len(indices):
            before = _normals(points[:, :3], indices, count)
            after = _normals(origin + grid * POSITION_STEP, indices, count)
            quantized = bool(np.linalg.norm(before - after, axis=1).max() <= normal_tolerance)
    else:
        origin = np.zeros(3)
        grid = np.zeros((0, 3))
        quantized = True
    uv, uv_min, uv_scale = _quantize(points[:, 3:7])
    color, color_min, color_scale = _quantize(vertices[:, 7:10])
    stride = STRIDE_QUANTIZED if quantized else STRIDE_FLOAT
    block = np.zeros((count, stride), dtype=np.uint8)
    if quantized:
        block[:, :6] = grid.astype("<u2").view(np.uint8).reshape(count, 6)
    else:
        block[:, :12] = np.ascontiguousarray(vertices[:, :3]).view(np.uint8).reshape(count, 12)
    block[:, stride - 14:stride - 6] = uv.view(np.uint8).reshape(count, 8)
    block[:, stride - 6:] = color.view(np.uint8).reshape(count, 6)
    flags = (FLAG_QUANTIZED if quantized else 0) | (FLAG_INDEX16 if count <= LEVELS else 0)
    head = bytearray(HEADER_SIZE)
    head[0:4] = np.uint32(stride).tobytes()
    head[4:8] = np.uint32(flags).tobytes()
    head[8:20] = origin.astype("<f4").tobytes()
    head[20:24] = np.float32(POSITION_STEP).tobytes()
    head[24:40] = uv_min.astype("<f4").tobytes()
    head[40:56] = uv_scale.astype("<f4").tobytes()
    head[56:68] = color_min.astype("<f4").tobytes()
    head[68:80] = color_scale.astype("<f4").tobytes()
    index_dtype = "<u2" if count <= LEVELS else "<u4"
    return bytes(head) + block.tobytes() + indices.astype(index_dtype).tobytes()


def write_batches(path: Path, batches) -> None:
    """按顺序写出各批。batches 是 (顶点数组, 索引数组) 的序列。"""
    with path.open("wb") as stream:
        for vertices, indices in batches:
            stream.write(encode_batch(vertices, indices))


def _layout(head) -> tuple[int, int, int]:
    """从批头前 8 字节读出 (批头长度, 顶点步长, 索引字节数)。"""
    if len(head) < 8:
        raise ValueError("scenery.bin 缺少批头")
    stride = int(np.frombuffer(head[0:4], dtype="<u4")[0])
    if stride == V2_VERTEX_SIZE:
        return V2_HEADER_SIZE, stride, 4
    if stride not in (STRIDE_QUANTIZED, STRIDE_FLOAT):
        raise ValueError(f"scenery.bin 顶点步长 {stride} 不受支持")
    flags = int(np.frombuffer(head[4:8], dtype="<u4")[0])
    return HEADER_SIZE, stride, 2 if flags & FLAG_INDEX16 else 4


def batch_length(head, vertices: int, indices: int) -> int:
    """按批头算出本批占用的字节数，含批头。head 给出批头起始处。"""
    header, stride, index_bytes = _layout(head)
    return header + vertices * stride + indices * index_bytes


def decode_batch(raw, offset: int, vertices: int, indices: int) -> tuple[np.ndarray, np.ndarray, int]:
    """读出一批的顶点与索引，返回 (顶点, 索引, 下一批的偏移)。

    顶点是 (顶点数, 10) 的 f32，索引是 u32。raw 可以是 bytes，也可以是 np.memmap。
    """
    view = memoryview(raw)
    if offset + 8 > len(view):
        raise ValueError("scenery.bin 缺少批头")
    header, stride, index_bytes = _layout(view[offset:offset + 8])
    if offset + header > len(view):
        raise ValueError("scenery.bin 缺少批头")
    head = view[offset:offset + header]
    start = offset + header
    length = vertices * stride + indices * index_bytes
    if start + length > len(view):
        raise ValueError(f"scenery.bin 剩余 {len(view) - start} 字节，无法读取 {vertices} 个顶点、{indices} 个索引")
    block = np.frombuffer(view[start:start + vertices * stride], dtype=np.uint8).reshape(vertices, stride)
    if stride == V2_VERTEX_SIZE:
        points = np.ascontiguousarray(block[:, :28]).view("<f4").reshape(vertices, 7).astype("<f8")
        color_min = np.frombuffer(head[8:20], dtype="<f4").astype("<f8")
        color_scale = np.frombuffer(head[20:32], dtype="<f4").astype("<f8")
        color_levels = np.ascontiguousarray(block[:, 28:]).view("<u2").reshape(vertices, 3).astype("<f8")
    else:
        origin = np.frombuffer(head[8:20], dtype="<f4").astype("<f8")
        step = float(np.frombuffer(head[20:24], dtype="<f4")[0])
        uv_min = np.frombuffer(head[24:40], dtype="<f4").astype("<f8")
        uv_scale = np.frombuffer(head[40:56], dtype="<f4").astype("<f8")
        color_min = np.frombuffer(head[56:68], dtype="<f4").astype("<f8")
        color_scale = np.frombuffer(head[68:80], dtype="<f4").astype("<f8")
        if stride == STRIDE_QUANTIZED:
            grid = np.ascontiguousarray(block[:, :6]).view("<u2").reshape(vertices, 3).astype("<f8")
            position = origin + grid * step
        else:
            position = np.ascontiguousarray(block[:, :12]).view("<f4").reshape(vertices, 3).astype("<f8")
        uv_levels = np.ascontiguousarray(block[:, stride - 14:stride - 6]).view("<u2").reshape(vertices, 4).astype("<f8")
        points = np.column_stack((position, uv_min + uv_levels * uv_scale))
        color_levels = np.ascontiguousarray(block[:, stride - 6:]).view("<u2").reshape(vertices, 3).astype("<f8")
    color = color_min + color_levels * color_scale
    faces = np.frombuffer(view[start + vertices * stride:start + length], dtype="<u2" if index_bytes == 2 else "<u4")
    return np.column_stack((points, color)).astype("<f4"), faces.astype("<u4"), start + length


def convert(raw: bytes, counts) -> bytes:
    """把最早的无批头格式按当前格式重写。counts 是各批的 (顶点数, 索引数)。"""
    out = bytearray()
    offset = 0
    for vertices, indices in counts:
        block = np.frombuffer(raw, dtype="<f4", count=vertices * LEGACY_FLOATS, offset=offset).reshape(vertices, LEGACY_FLOATS)
        faces = np.frombuffer(raw, dtype="<u4", count=indices, offset=offset + vertices * LEGACY_VERTEX_SIZE)
        offset += vertices * LEGACY_VERTEX_SIZE + indices * 4
        out += encode_batch(block, faces)
    if offset != len(raw):
        raise ValueError(f"scenery.bin 清单应为 {offset} 字节，实际 {len(raw)}")
    return bytes(out)


def recompress(raw, counts) -> bytes:
    """把带批头的格式（上一版或当前格式）按当前格式重写。"""
    out = bytearray()
    offset = 0
    for vertices, indices in counts:
        points, faces, offset = decode_batch(raw, offset, vertices, indices)
        out += encode_batch(points, faces)
    if offset != len(raw):
        raise ValueError(f"scenery.bin 清单应为 {offset} 字节，实际 {len(raw)}")
    return bytes(out)


def batched(raw, counts) -> bool:
    """判断 raw 是否按带批头的格式排列：各批按批头走完正好用完整个文件。

    最早的无批头格式靠这个判定区分，避免把首浮点数恰好像步长的旧文件误认成批头。
    """
    offset = 0
    try:
        for vertices, indices in counts:
            if offset + 8 > len(raw):
                return False
            offset += batch_length(raw[offset:offset + 8], vertices, indices)
    except (ValueError, IndexError):
        return False
    return offset == len(raw)


def convert_directory(directory: Path) -> tuple[int, int, int]:
    """把一个场景目录下的 scenery.bin 改写成当前格式。返回 (批数, 旧字节, 新字节)。"""
    directory = Path(directory)
    source = directory / "scenery.bin"
    if source.is_symlink():
        # 同一场景的别名目录指向同一份网格，只转换实际文件。
        return 0, 0, 0
    raw = source.read_bytes()
    info = json.loads((directory / "map.json").read_text())
    counts = [(batch["vertices"], batch["indices"]) for batch in info["batches"]]
    if not batched(raw, counts):
        new = convert(raw, counts)
    elif int.from_bytes(raw[0:4], "little") in (STRIDE_QUANTIZED, STRIDE_FLOAT):
        # 已经是当前格式，不必重复转换。
        return len(counts), len(raw), len(raw)
    else:
        new = recompress(raw, counts)
    # 发布验收目录可能与原件共用硬链接。另写后替换，不改其他目录的 inode。
    from tempfile import NamedTemporaryFile
    with NamedTemporaryFile(dir=directory, delete=False) as temp:
        temp.write(new)
    Path(temp.name).replace(source)
    return len(counts), len(raw), len(new)


def convert_objects(source: Path, props: Path) -> tuple[int, int, int]:
    """改写只装了部分批次的物件缓冲。批数与顶点数取自道具清单。"""
    from hashlib import sha256
    from tempfile import TemporaryDirectory

    manifest = props.read_bytes()
    info = json.loads(manifest)
    counts = [(piece["vertices"], piece["indices"]) for piece in info["pieces"]]
    raw = source.read_bytes()
    files = info.get("files")
    if files is not None and files.get(source.name) != sha256(raw).hexdigest():
        raise ValueError(f"转换前物件校验失败 {source}")
    new = recompress(raw, counts) if batched(raw, counts) else convert(raw, counts)
    if files is None:
        source.write_bytes(new)
    else:
        files[source.name] = sha256(new).hexdigest()
        with TemporaryDirectory(dir=source.parent) as work, TemporaryDirectory(dir=props.parent) as meta:
            output = Path(work) / source.name
            index = Path(meta) / props.name
            output.write_bytes(new)
            index.write_text(json.dumps(info, ensure_ascii=False, indent=2))
            if props.read_bytes() != manifest or source.read_bytes() != raw:
                raise ValueError("转换期间物件或清单已变化")
            output.replace(source)
            try:
                index.replace(props)
            except OSError:
                output.write_bytes(raw)
                output.replace(source)
                raise
    return len(counts), len(raw), len(new)
