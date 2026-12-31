"""本机 Wasm 预压缩和 HTTP 内容协商。两个游戏保持各自的文件和入口。"""
from functools import lru_cache
from hashlib import sha256
from pathlib import Path
import os
import tempfile


def accepts_br(header):
    choices = {}
    for item in header.lower().split(","):
        name, *options = item.strip().split(";")
        quality = 1.
        for option in options:
            key, _, value = option.partition("=")
            if key.strip() == "q":
                try:
                    quality = float(value)
                except ValueError:
                    quality = 0.
        choices[name.strip()] = quality
    br = choices.get("br", choices.get("*", 0.))
    return 0 < br <= 1 and br >= choices.get("identity", 0.)


def prepare(path, *, quality=10):
    """只在制包时选择压缩级别，程序原件、协商和回读校验保持一致。"""
    import brotli
    raw = path.read_bytes()
    if raw[:8] != b"\0asm\x01\0\0\0":
        raise ValueError(f"{path} 不是 Wasm 1 模块")
    encoded = brotli.compress(raw, quality=quality, lgwin=24)
    if brotli.decompress(encoded) != raw:
        raise ValueError(f"{path} Brotli 回读不一致")
    hashes = (sha256(raw).hexdigest() + " " + sha256(encoded).hexdigest()).encode()
    for suffix, data in [(".br", encoded), (".br.sha256", hashes)]:
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
            tmp.write(data)
        os.replace(tmp.name, str(path) + suffix)
    print(f"{path} 原始 {len(raw):,} 字节，Brotli {len(encoded):,} 字节")


@lru_cache(maxsize=8)
def _verified(path, compressed, checksum, version):
    # 构建期间原件可能已换新，不能将上一批缓存拼到新 JS 上。
    raw, encoded = checksum.read_text().split()
    if raw != sha256(path.read_bytes()).hexdigest() or encoded != sha256(compressed.read_bytes()).hexdigest():
        raise ValueError(f"{path} 与 Brotli 压缩包版本不一致，请重建网页客户端")
    return compressed


def representation(path, header):
    if path.suffix != ".wasm" or not accepts_br(header):
        return path
    compressed = Path(str(path) + ".br")
    checksum = Path(str(compressed) + ".sha256")
    if not compressed.is_file() and not checksum.is_file():
        return path
    version = tuple((s.st_ino, s.st_size, s.st_mtime_ns) for s in map(Path.stat, (path, compressed, checksum)))
    return _verified(path, compressed, checksum, version)


if __name__ == "__main__":
    import argparse
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--quality", type=int, choices=range(12), default=10)
    cli.add_argument("files", nargs="+", type=Path)
    args = cli.parse_args()
    for filename in args.files:
        prepare(filename, quality=args.quality)
