"""逐层逐级转换已审核的 ASTC 成品，颜色和透明度数据分离的贴图只转换颜色。"""
from pathlib import Path
import etcpak
import numpy as np
from astc_encoder import ASTCConfig, ASTCContext, ASTCImage, ASTCProfile, ASTCSwizzle, ASTCType

from .bc import FORMATS, decode_bc7, read_ktx2, write_ktx
from .texture import ASTC_4X4_SRGB

# 每次解码都新建上下文会拖慢整体速度，按源块大小建一份复用。
DECODER = ASTCContext(ASTCConfig(ASTCProfile.LDR_SRGB, 4, 4, quality=60), 1)
SWIZZLE = ASTCSwizzle.from_str("RGBA")


def pad4(rgba: np.ndarray) -> np.ndarray:
    """补齐到 4 的倍数。边缘像素复制过去，避免补齐区把块内插值拉向黑边。"""
    height, width, _ = rgba.shape
    padded_h, padded_w = (height + 3) // 4 * 4, (width + 3) // 4 * 4
    if (padded_h, padded_w) == (height, width):
        return rgba
    out = np.zeros((padded_h, padded_w, 4), dtype=np.uint8)
    out[:height, :width] = rgba
    out[height:, :width] = rgba[height - 1:height]
    out[:, width:] = out[:, width - 1:width]
    return out


def decode_level(source: dict, level: int, width: int, height: int) -> list[np.ndarray]:
    offset, size, _ = source["index"][level]
    per_layer = ((width + 3) // 4) * ((height + 3) // 4) * 16
    if size != per_layer * source["layers"]:
        raise ValueError(f"级别 {level} 数据 {size} 字节与 {source['layers']} 层 {per_layer} 字节不符")
    layers = []
    for layer in range(source["layers"]):
        chunk = source["data"][offset + layer * per_layer: offset + (layer + 1) * per_layer]
        image = ASTCImage(ASTCType.U8, width, height)
        result = DECODER.decompress(bytes(chunk), image, SWIZZLE)
        layers.append(np.frombuffer(result.data, dtype="u1").reshape(height, width, 4))
    return layers


def encode_level(rgba: np.ndarray, fmt: dict, cutoff: int) -> bytes:
    """只重编回读后跨过裁切阈值的块，逐像素保留 ASTC 裁切结果。"""
    padded = pad4(rgba)
    height, width = padded.shape[:2]
    blocks = fmt["encode"](padded.tobytes(), width, height)
    if fmt["name"] != "bc7" or cutoff <= 0:
        return blocks
    target = padded[..., 3] >= cutoff
    mask = decode_bc7(blocks, width, height)[..., 3] >= cutoff
    bad = (target != mask).reshape(height // 4, 4, width // 4, 4).any(axis=(1, 3))
    if not bad.any():
        return blocks

    # 每块独立编码，将待修的块纵向排列成窄条，避免逐块调用编码器。
    result = np.frombuffer(blocks, dtype=np.uint8).reshape(-1, 16).copy()
    source = padded.reshape(height // 4, 4, width // 4, 4, 4).swapaxes(1, 2)[bad]
    indices = np.flatnonzero(bad)
    # BC7 模式 5 独立编码透明度，避免颜色插值迫使边缘像素越过阈值。
    params = etcpak.BC7CompressBlockParams()
    params.m_mode_mask = 1 << 5
    params.m_force_alpha = True
    for gap in (0, 2, 4, 8, 16, 32, 64, 128, 255):
        pixels = source.copy()
        alpha = pixels[..., 3]
        visible = alpha >= cutoff
        alpha[visible] = np.maximum(alpha[visible], min(255, cutoff + gap))
        alpha[~visible] = np.minimum(alpha[~visible], max(0, cutoff - 1 - gap))
        encoded = fmt["encode"](pixels.tobytes(), 4, 4 * len(indices), params)
        decoded = decode_bc7(encoded, 4, 4 * len(indices)).reshape(pixels.shape)
        ok = ((decoded[..., 3] >= cutoff) == visible).all(axis=(1, 2))
        result[indices[ok]] = np.frombuffer(encoded, dtype=np.uint8).reshape(-1, 16)[ok]
        if ok.all():
            return result.tobytes()
        indices, source = indices[~ok], source[~ok]
    raise ValueError(f"BC7 {width}×{height} 裁切阈值 {cutoff} 仍有 {len(indices)} 块不符")


def convert(source: Path, dest: Path, fmt: dict, threshold: int = 0) -> int:
    src = read_ktx2(source)
    if src["vk"] != ASTC_4X4_SRGB:
        raise ValueError(f"{source} 不是 ASTC 4×4 sRGB（vkFormat {src['vk']}）")
    levels = []
    for level in range(src["levels"]):
        width, height = max(src["width"] >> level, 1), max(src["height"] >> level, 1)
        encoded = bytearray()
        for rgba in decode_level(src, level, width, height):
            blocks = encode_level(rgba, fmt, threshold)
            padded_w, padded_h = (width + 3) // 4 * 4, (height + 3) // 4 * 4
            if len(blocks) != (padded_w // 4) * (padded_h // 4) * 16:
                raise ValueError(f"{source} 级别 {level} 的块数错误")
            encoded.extend(blocks)
        levels.append(encoded)
    write_ktx(dest, src["width"], src["height"], src["layers"], levels, fmt["vk"], fmt["model"],
              array=src["layer_count"] != 0)
    return dest.stat().st_size


def convert_raw(source: Path, dest: Path) -> None:
    """裸 ASTC 单层颜色图。尺寸保留原像素，编码时复制边缘补到整块。"""
    raw = source.read_bytes()
    if len(raw) < 16 or raw[:4] != bytes.fromhex("13aba15c") or raw[6] != 1 or raw[13:16] != bytes([1, 0, 0]):
        raise ValueError(f"{source} 需要单层二维 ASTC")
    block = tuple(raw[4:6])
    w, h = (int.from_bytes(raw[i:i+3], "little") for i in (7, 10))
    if block not in ((4, 4), (8, 6)) or not w or not h:
        raise ValueError(f"{source} 尺寸 {w}×{h} 或分块 {block} 不符")
    x, y = block
    if len(raw) != 16 + ((w+x-1)//x)*((h+y-1)//y)*16:
        raise ValueError(f"{source} 的 ASTC 块数错误")
    decoder = DECODER if block == (4, 4) else ASTCContext(ASTCConfig(ASTCProfile.LDR_SRGB, x, y, quality=60), 1)
    pixels = decoder.decompress(raw[16:], ASTCImage(ASTCType.U8, w, h), SWIZZLE)
    rgba = np.frombuffer(pixels.data, dtype="u1").reshape(h, w, 4)
    fmt = FORMATS["bc7"]
    write_ktx(dest, w, h, 1, [encode_level(rgba, fmt, 0)], fmt["vk"], fmt["model"])
