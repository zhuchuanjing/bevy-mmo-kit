"""块压缩贴图的读写和 BC7 回读。"""
from pathlib import Path
import numpy as np
import etcpak
import texture2ddecoder as t2d
from .ktx2 import KTX2, read_ktx2, _write_ktx

FORMATS = {
    "bc7": dict(name="bc7", vk=146, model=134, encode=etcpak.compress_bc7),
    "bc1": dict(name="bc1", vk=132, model=128, encode=etcpak.compress_bc1),
    "bc3": dict(name="bc3", vk=138, model=130, encode=etcpak.compress_bc3),
}


def write_ktx(path: Path, width: int, height: int, layers: int, data: list[bytes], vk: int, model: int,
              *, array: bool = False) -> None:
    """写入 BC。单层默认是二维图，作为数组绑定时传 array=True。"""
    _write_ktx(path, width, height, layers, data, vk, model, 4, array)


def decode_bc7(blocks: bytes, width: int, height: int) -> np.ndarray:
    """回读编码结果。解码库给的是 BGRA，这里换回 RGBA。"""
    raw = np.frombuffer(t2d.decode_bc7(blocks, width, height), dtype=np.uint8).reshape(height, width, 4)
    return raw[:, :, [2, 1, 0, 3]]
