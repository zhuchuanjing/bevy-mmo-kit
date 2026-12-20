#!/usr/bin/env python3
"""剥离 wasm 的 name 自定义段。

Rust 把泛型实例化的符号名和全局变量名写入 name 段。wasm-bindgen 依靠栈指针的名称生成线程初始化代码。
生成胶水后再剥离 name 段，浏览器仍可正常编译与实例化模块。

用法：wasm_strip.py <wasm 文件> [...]
"""
import sys


def uleb(data: bytes, pos: int) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        byte = data[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return result, pos
        shift += 7


def strip_name(data: bytes) -> tuple[bytes, int]:
    if data[:4] != b"\x00asm":
        raise ValueError("不是 wasm 文件")
    out = bytearray(data[:8])
    pos = 8
    saved = 0
    while pos < len(data):
        start = pos
        section = data[pos]
        pos += 1
        size, pos = uleb(data, pos)
        body = pos
        end = body + size
        if section == 0:
            name_len, name_pos = uleb(data, body)
            if data[name_pos:name_pos + name_len] == b"name":
                saved += end - start
                pos = end
                continue
        out += data[start:end]
        pos = end
    return bytes(out), saved


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    for path in argv[1:]:
        with open(path, "rb") as handle:
            data = handle.read()
        stripped, saved = strip_name(data)
        if saved == 0:
            print(f"{path}: 无 name 段，体积 {len(data)}")
            continue
        with open(path, "wb") as handle:
            handle.write(stripped)
        print(f"{path}: {len(data)} -> {len(stripped)} 字节，省 {saved} 字节")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
