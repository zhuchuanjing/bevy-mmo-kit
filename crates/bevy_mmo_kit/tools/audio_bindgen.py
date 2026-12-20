"""仅将给定 wasm-bindgen 模块中的 WebAudio 构造器接到同目录 audio.js。"""
import argparse
from pathlib import Path


_IMPORT = 'import { installAudioGesture } from "./audio.js";\n'
_NATIVE = ("const lAudioContext = (typeof AudioContext !== 'undefined' ? AudioContext : "
           "(typeof webkitAudioContext !== 'undefined' ? webkitAudioContext : undefined));")
_GAME = "const lAudioContext = installAudioGesture();"


def patch(source: str) -> str:
    if source.count("const lAudioContext = ") != 1 or "new lAudioContext(" not in source:
        raise ValueError("未找到唯一的 wasm-bindgen AudioContext 构造器，请核对产物")
    if source.count(_IMPORT) == 1 and _GAME in source:
        return source
    if _NATIVE not in source or "installAudioGesture" in source:
        raise ValueError("wasm-bindgen 音频绑定格式发生变化，请核对生成代码")
    return _IMPORT + source.replace(_NATIVE, _GAME, 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("modules", type=Path, nargs="+")
    args = parser.parse_args()
    updates = {}
    for path in args.modules:
        source = path.read_text(encoding="utf-8")
        try:
            updated = patch(source)
        except ValueError as exc:
            parser.error(f"{path} {exc}")
        if updated != source:
            updates[path] = updated
    for path, source in updates.items():
        path.write_text(source, encoding="utf-8")


if __name__ == "__main__":
    main()
