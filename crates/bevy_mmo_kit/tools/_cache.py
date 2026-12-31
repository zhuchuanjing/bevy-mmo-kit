"""转换工具共用的产物校验。缓存键和多文件的摘要顺序由各编码器决定。"""
from hashlib import sha256
import os
from pathlib import Path
import tempfile


def digest(path):
    """只核对摘要时不必为整个产物分配一份 bytes。"""
    result = sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(256 * 1024), b""):
            result.update(chunk)
    return result.digest()


def valid(target, stamp):
    return stamp.is_file() and target.is_file() and stamp.read_bytes() == digest(target)


def write(path, data):
    """临时文件与目标同目录，替换失败不留下半个产物。"""
    stream = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    try:
        with stream:
            stream.write(data)
        os.replace(stream.name, path)
    except BaseException:
        Path(stream.name).unlink(missing_ok=True)
        raise


def store(target, stamp, data):
    target.parent.mkdir(parents=True, exist_ok=True)
    write(target, data)
    write(stamp, sha256(data).digest())
    return target


def verified_pages(dest, entries):
    """按目录中的 (摘要, 可选长度) 验证。重复引用同一页只读一次，缺失或损坏返回 None。"""
    files = {}
    for key, size in entries:
        name = key.hex() + ".bin"
        if name in files and size is None:
            continue
        path = dest / name
        if not path.is_file() or (size is not None and path.stat().st_size != size):
            return None
        if name not in files:
            if digest(path) != key:
                return None
            files[name] = path
    return files


def store_pages(dest, pages):
    """重建缺页时保留已核对的同内容页。"""
    dest.mkdir(parents=True, exist_ok=True)
    files = {}
    for name, body in pages.items():
        path = dest / name
        if not path.is_file() or path.read_bytes() != body:
            write(path, body)
        files[name] = path
    return files
