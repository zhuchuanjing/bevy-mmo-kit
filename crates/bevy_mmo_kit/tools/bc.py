"""块压缩贴图的读写和 BC7 回读。"""
import struct
from pathlib import Path
import numpy as np
import etcpak
import texture2ddecoder as t2d
from .texture import KTX2

FORMATS = {
    "bc7": dict(name="bc7", vk=146, model=134, encode=etcpak.compress_bc7),
    "bc1": dict(name="bc1", vk=132, model=128, encode=etcpak.compress_bc1),
    "bc3": dict(name="bc3", vk=138, model=130, encode=etcpak.compress_bc3),
}
def read_ktx2(path: Path) -> dict:
    data = path.read_bytes()
    if data[:12] != KTX2:
        raise ValueError(f"{path} 不是 KTX2")
    vk, _, width, height, depth, layers, faces, levels, supercompression, _, _, _, _, _, _ = struct.unpack_from("<13I2Q", data, 12)
    if supercompression:
        raise ValueError(f"{path} 使用了超压缩 {supercompression}")
    if depth or faces != 1:
        raise ValueError(f"{path} 不是二维图集")
    index = [struct.unpack_from("<QQQ", data, 80 + 24 * i) for i in range(levels)]
    return dict(vk=vk, width=width, height=height, layers=max(layers, 1), levels=levels, index=index, data=data)


def write_ktx(path: Path, width: int, height: int, layers: int, data: list[bytes], vk: int, model: int) -> None:
    # 单个采样覆盖整个块，位长 127，采样值范围写满。
    dfd = struct.pack("<IIHH8B8BHBBIII", 44, 0, 2, 40, model, 1, 2, 0, 3, 3, 0, 0, 16,
                      0, 0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 0, 0xffffffff)
    start = 80 + 24 * len(data)
    header = KTX2 + struct.pack("<13I2Q", vk, 1, width, height, 0, layers if layers > 1 else 0, 1, len(data), 0,
                                start, len(dfd), 0, 0, 0, 0)
    body = bytearray(dfd)
    body.extend(bytes(-(start + len(body)) % 16))
    offsets = []
    for mip in reversed(data):
        offsets.append(struct.pack("<QQQ", start + len(body), len(mip), len(mip)))
        body.extend(mip)
    tmp = path.with_suffix(".part")
    tmp.write_bytes(header + b"".join(reversed(offsets)) + body)
    tmp.replace(path)


def decode_bc7(blocks: bytes, width: int, height: int) -> np.ndarray:
    """回读编码结果。解码库给的是 BGRA，这里换回 RGBA。"""
    raw = np.frombuffer(t2d.decode_bc7(blocks, width, height), dtype=np.uint8).reshape(height, width, 4)
    return raw[:, :, [2, 1, 0, 3]]
