"""保持透明覆盖率的 mip 链和 KTX2 块布局。"""
import struct
import numpy as np
from PIL import Image, ImageFilter

KTX2 = b"\xabKTX 20\xbb\r\n\x1a\n"
ASTC_4X4_SRGB = 158
ASTC_6X6_SRGB = 166


def to_linear(srgb: np.ndarray) -> np.ndarray:
    return np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)


def to_srgb(linear: np.ndarray) -> np.ndarray:
    return np.where(linear <= 0.0031308, 12.92 * linear, 1.055 * linear ** (1 / 2.4) - 0.055)


def alpha_coverage(alpha: np.ndarray, threshold: int) -> float:
    return float(np.mean(alpha >= threshold))


def correct_coverage(alpha: np.ndarray, threshold: int, coverage: float) -> np.ndarray:
    if min(alpha.shape) < 4 or not 0 < coverage < 1:
        return alpha
    # 找到最接近原覆盖率的裁切值，同等误差时保留原透明度。
    counts = np.bincount(alpha.ravel(), minlength=256)
    covered = np.cumsum(counts[::-1])[::-1]
    expected = round(coverage * alpha.size)
    clip = min(range(1, 256), key=lambda value: (abs(int(covered[value]) - expected), abs(value - threshold)))
    gain = np.clip(threshold / clip, 0.78, 1.60)
    return np.rint(alpha.astype(np.float32) * gain).clip(0, 255).astype(np.uint8)


def fill_transparent_edges(pixels: np.ndarray) -> np.ndarray:
    """在完全透明像素中复制临近叶片颜色，避免双线性采样混入原底色。"""
    result = pixels.copy()
    rgb = result[:, :, :3]
    known = result[:, :, 3] > 0
    for width in (1, 1):
        filled = known.copy()
        for axis, offset in ((0, -width), (0, width), (1, -width), (1, width)):
            candidates = np.roll(known, offset, axis)
            take = candidates & ~filled
            rgb[take] = np.roll(rgb, offset, axis)[take]
            filled |= take
        known = filled
    return result


# sRGB 块格式编号到块边长的对应，KTX2 头部与 DFD 都按它写。
BLOCKS = {4: ASTC_4X4_SRGB, 6: ASTC_6X6_SRGB}


def levels(raw, cutoff, ground):
    width, height = raw.size
    # 文件按原始像素宽高编码，尾块由 ASTC 编码器处理。非整块尺寸由客户端逐级读取有效区域。
    if width < 1 or height < 1:
        raise ValueError(raw.size)
    if ground:
        # 原版的地表在接缝处平铺。使用环绕边界作轻度反锐化，不改变权重图、光照图。
        tiled = Image.fromarray(np.pad(np.asarray(raw), ((3,3),(3,3),(0,0)),mode="wrap"))
        raw = tiled.filter(ImageFilter.UnsharpMask(radius=1.0,percent=32,threshold=4)).crop((3,3,3+width,3+height))
    rgba = np.asarray(raw)
    yield fill_transparent_edges(rgba) if cutoff else rgba
    alpha = rgba[:,:,3].astype(np.float32)/255
    coverage = np.mean(rgba[:,:,3] >= cutoff)
    linear = to_linear(rgba[:,:,:3].astype(np.float32)/255)
    if cutoff:
        linear *= alpha[:,:,None]
    def reduce(c):
        return np.asarray(Image.fromarray(c).resize((width,height),Image.Resampling.LANCZOS))
    while width > 1 or height > 1:
        width,height = max(width//2,1),max(height//2,1)
        alpha = reduce(alpha).clip(0.,1.)
        linear = np.stack([reduce(c) for c in linear.transpose(2,0,1)],axis=-1)
        rgb = linear / np.maximum(alpha[:,:,None],1e-6) if cutoff else linear
        rgb = np.rint(to_srgb(rgb.clip(0.,1.))*255).astype(np.uint8)
        a = np.rint(alpha*255).astype(np.uint8)
        if cutoff:
            a = correct_coverage(a,cutoff,coverage)
        mip = np.dstack((rgb,a))
        yield fill_transparent_edges(mip) if cutoff else mip


def write_ktx(path,w,h,layers,data,block=4):
    # KHR_DF_MODEL_ASTC, BT.709, sRGB, 128 位块。KTX2 偏移表从最大 mip 起，负载从最小 mip 起。
    dfd=struct.pack("<IIHH8B8BHBBIII",44,0,2,40,162,1,2,0,block-1,block-1,0,0,16,0,0,0,0,0,0,0,0,127,0,0,0,0xffffffff)
    start=80+24*len(data)
    header=KTX2+struct.pack("<13I2Q",BLOCKS[block],1,w,h,0,layers if layers>1 else 0,1,len(data),0,start,len(dfd),0,0,0,0)
    body=bytearray(dfd)
    body.extend(bytes(-(start+len(body))%16))
    offsets=[]
    for mip in reversed(data):
        offsets.append(struct.pack("<QQQ",start+len(body),len(mip),len(mip)))
        body.extend(mip)
    tmp=path.with_suffix(".part")
    tmp.write_bytes(header+b''.join(reversed(offsets))+body)
    tmp.replace(path)
