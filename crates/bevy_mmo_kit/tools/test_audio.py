"""只使用内存中的静音样本验证两代容器和网页接线，不依赖游戏文件。"""
import lzma
from struct import pack
import unittest

from .audio import checked_payload, extract
from .audio_bindgen import patch


def silence():
    fmt = pack("<4sIHHIIHH", b"fmt ", 16, 1, 1, 8000, 16000, 2, 16)
    body = b"WAVE" + fmt + pack("<4sIh", b"data", 2, 0)
    return b"RIFF" + pack("<I", len(body)) + body


def bundle(version, raw, storage=1, cls=83):
    clip = pack("<I4s5I", 2, b"qa", 2, 20, 0, storage, len(raw)) + raw
    clip += bytes(-len(clip) % 4)
    table = b"3.x.x\0" + pack("<4I", 5, 0, 0, 1)
    if version == 2:
        meta = b"\0" + table + pack("<IIIIHH", 1, 16, len(clip), cls, cls, 0)
        asset = pack(">4I", len(meta), 16+len(clip)+len(meta), 8, 0) + clip + meta
    else:
        meta = table + pack("<IIIIHH", 1, 0, len(clip), cls, cls, 0)
        asset = pack(">4I", len(meta), 128+len(clip), 9, 128) + bytes(4) + meta
        asset = asset.ljust(128, b"\0") + clip
    plain = pack(">I", 1) + b"test\0" + pack(">II", 17, len(asset)) + asset
    compressed = lzma.compress(plain, format=lzma.FORMAT_ALONE, preset=1)
    total = 64 + len(compressed)
    head = b"UnityWeb\0" + pack(">I", version) + b"3.x.x\x003.5.0f5\0"
    head += pack(">7I", total, 64, 1, 1, len(compressed), len(plain), total)
    if version == 3:
        head += pack(">I", 17)
    return head.ljust(64, b"\0") + compressed


class AudioTests(unittest.TestCase):
    def test_unityweb(self):
        for v in (2, 3):
            data = bundle(v, silence())
            self.assertEqual(extract(data), silence())
            for i in range(len(data)):
                with self.assertRaises(ValueError):
                    extract(data[:i])

    def test_invalid_asset(self):
        for data in (bundle(2, silence(), storage=0), bundle(3, silence(), cls=1),
                     bundle(3, silence()[:-1]), bundle(3, silence()+b"bad")):
            with self.assertRaises(ValueError):
                extract(data)

    def test_invalid_payload(self):
        for codec, raw in ((14, b""), (14, b"OggS"+bytes(23)), (20, b"RIFF\x04\0\0\0WAVE"),
                           (20, silence()[:40]+bytes([255])*4+bytes(2)), (0, silence())):
            with self.assertRaises(ValueError):
                checked_payload(codec, raw)

    def test_patch(self):
        src = ("const lAudioContext = (typeof AudioContext !== 'undefined' ? AudioContext : "
               "(typeof webkitAudioContext !== 'undefined' ? webkitAudioContext : undefined));\n"
               "const context = new lAudioContext(arg0);")
        result = patch(src)
        self.assertEqual(patch(result), result)
        self.assertIn("const lAudioContext = installAudioGesture();", result)
        for bad in ("", src+src, src.replace("typeof", "changed")):
            with self.assertRaises(ValueError):
                patch(bad)
