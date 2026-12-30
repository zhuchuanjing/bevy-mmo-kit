"""二维块压缩贴图的 KTX2 头、层数与 mip 顺序。"""
import struct
from pathlib import Path

KTX2 = b"\xabKTX 20\xbb\r\n\x1a\n"


def _header(path, data):
    if len(data) < 80 or data[:12] != KTX2:
        raise ValueError(f"{path} 不是完整的 KTX2 头")
    vk, _, width, height, depth, layers, faces, levels, compression = struct.unpack_from("<9I", data, 12)
    if compression:
        raise ValueError(f"{path} 使用了超压缩 {compression}")
    if depth or faces != 1:
        raise ValueError(f"{path} 不是二维图集")
    return vk, width, height, layers, levels


def layer_count(path: Path) -> int:
    """只读头部。普通二维图返回 0，二维数组返回实际层数。"""
    with path.open("rb") as stream:
        return _header(path, stream.read(80))[3]


def read_ktx2(path: Path) -> dict:
    data = path.read_bytes()
    vk, width, height, layers, levels = _header(path, data)
    if 80 + 24 * levels > len(data):
        raise ValueError(f"{path} 的 {levels} 级 mip 索引不完整")
    index = [struct.unpack_from("<QQQ", data, 80 + 24 * i) for i in range(levels)]
    return dict(vk=vk, width=width, height=height, layer_count=layers, layers=max(layers, 1),
                levels=levels, index=index, data=data)


def _write_ktx(path, width, height, layers, data, vk, model, block, array):
    if layers < 0 or (array and not layers):
        raise ValueError(f"{path} 的数组层数 {layers} 无效")
    count = layers if array or layers > 1 else 0
    # BT.709、sRGB。偏移表从最大 mip 起，文件中的块从最小 mip 起。
    dfd = struct.pack("<IIHH8B8BHBBIII", 44, 0, 2, 40, model, 1, 2, 0, block-1, block-1, 0, 0,
                      16, 0, 0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 0, 0xffffffff)
    start = 80 + 24 * len(data)
    header = KTX2 + struct.pack("<13I2Q", vk, 1, width, height, 0, count, 1, len(data), 0,
                                start, len(dfd), 0, 0, 0, 0)
    padding = bytes(-(start + len(dfd)) % 16)
    offset = start + len(dfd) + len(padding)
    offsets = []
    for mip in reversed(data):
        offsets.append(struct.pack("<QQQ", offset, len(mip), len(mip)))
        offset += len(mip)
    # 逐级写入，避免为大数组再拼两份完整负载。
    tmp = path.with_suffix(".part")
    with tmp.open("wb") as stream:
        stream.write(header)
        stream.writelines(reversed(offsets))
        stream.write(dfd)
        stream.write(padding)
        stream.writelines(reversed(data))
    tmp.replace(path)
