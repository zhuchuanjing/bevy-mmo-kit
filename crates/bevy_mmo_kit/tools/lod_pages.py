"""把中远档索引随地物属性页或地形块下载，原件的顶点与着色属性不复制。"""
from functools import lru_cache
from hashlib import sha256
import os
from pathlib import Path
import struct
import subprocess
import tempfile

import numpy as np

HERE = Path(__file__).resolve().parent
BAKER = HERE / "bake_lod.rs"
REDUCE = HERE.parent / "src/lod/reduce.rs"
SIGNATURE = sha256(Path(__file__).read_bytes() + BAKER.read_bytes() + REDUCE.read_bytes()).digest()
EMPTY = 0xffffffff


@lru_cache(maxsize=1)
def compiler(cache, meshopt):
    """与 kit 依赖同版的 meshopt-rs 无第三方依赖，避免构建脚本内嵌套启动 Cargo。"""
    src = meshopt / "src/lib.rs"
    if meshopt.name != "meshopt-rs-0.1.2" or not src.is_file():
        raise ValueError(f"缺少与引擎同版的网格简化器 {src}")
    stamp = sha256(SIGNATURE + subprocess.check_output(["rustc", "-vV"])).hexdigest()[:20]
    target = cache / ("bake-lod-" + stamp + (".exe" if os.name == "nt" else ""))
    if not target.is_file():
        with tempfile.TemporaryDirectory(dir=cache) as tmp:
            lib = Path(tmp) / "libmeshopt_rs.rlib"
            subprocess.run(["rustc", "--cap-lints=allow", "--crate-type=rlib", "--crate-name=meshopt_rs", "--edition=2021",
                            "--cfg", 'feature="experimental"', "-O", src, "-o", lib], check=True)
            out = Path(tmp) / target.name
            subprocess.run(["rustc", "--edition=2024", "-O", "--extern", f"meshopt_rs={lib}", BAKER, "-o", out], check=True)
            out.replace(target)
    return target


class Bake:
    def __init__(self, program, crowns, field):
        self.program = program
        self.crowns = crowns
        self.field = field
        self.input = bytearray()
        self.props = {}

    def model(self, i, positions, ids):
        # 渲染端把原始索引按 0、2、1 次序写入 Bevy。
        faces = ids.reshape(-1, 3)[:, [0, 2, 1]].astype("<u4").tobytes()
        crown = self.crowns[i]
        self.props[i] = (len(positions), crown)
        for kind in ((3, 4) if crown else (2,)):
            self.input.extend(struct.pack("<3I", kind, len(positions), ids.size))
            self.input.extend(positions.astype("<f4", copy=False).tobytes())
            self.input.extend(faces)

    def tiles(self):
        if self.field is None:
            return
        h = self.field
        # 高度误差只依赖 Y 值和格点序号，不依赖水平世界原点。
        for span, compact in [(32, False), (32, True), (64, False)]:
            for x in range(0, len(h)-1, span):
                for z in range(0, h.shape[1]-1, span):
                    patch = h[x:x+span+1, z:z+span+1]
                    nx, nz = patch.shape
                    pos = np.zeros((nx, nz, 3), "<f4")
                    pos[:, :, 0] = np.arange(nx)[:, None]
                    pos[:, :, 1] = patch
                    self.input.extend(struct.pack("<3I", compact, patch.size, (nx-1)*(nz-1)*6))
                    self.input.extend(pos.tobytes())
                    yield patch.size, (span, compact, x//(span*4), z//(span*4))

    def finish(self, records, chunks):
        tiles = list(self.tiles())
        data = subprocess.run([self.program], input=self.input, stdout=subprocess.PIPE, check=True).stdout
        self.input.clear()
        cursor = 0
        def read(n):
            nonlocal cursor
            start = cursor
            for _ in range(2):
                count, = struct.unpack_from("<I", data, cursor)
                cursor += 4 + count * (2 if n <= 65536 else 4)
            return data[start:cursor] if cursor > start+8 else b""

        directory = bytearray()
        previous = {}
        for i, (template, _) in enumerate(records):
            if template is None:
                directory.extend(struct.pack("<II", EMPTY, EMPTY))
                continue
            n, crown = self.props[i]
            page = template[0]
            def save():
                raw = read(n)
                if not raw:
                    return EMPTY
                key = (page, raw)
                if key not in previous:
                    previous[key] = len(chunks[page])
                    chunks[page].extend(raw)
                return previous[key]
            normal = save()
            directory.extend(struct.pack("<II", normal, save() if crown else normal))
        cells = {}
        offsets = bytearray()
        terrain = []
        for n, cell in tiles:
            raw = read(n)
            if not raw:
                offsets.extend(struct.pack("<II", EMPTY, EMPTY))
                continue
            if cell not in cells or len(terrain[cells[cell]]) + len(raw) > 256*1024:
                cells[cell] = len(terrain)
                terrain.append(bytearray())
            page = cells[cell]
            offsets.extend(struct.pack("<II", page, len(terrain[page])))
            terrain[page].extend(raw)
        if cursor != len(data):
            raise ValueError(f"LOD 索引读取 {cursor}，实际 {len(data)}")
        footer = bytearray(struct.pack("<4sIII", b"LOD1", len(records), len(tiles), len(terrain)))
        pages = {}
        for raw in terrain:
            digest = sha256(raw)
            footer.extend(struct.pack("<32sI", digest.digest(), len(raw)))
            pages[digest.hexdigest()+".bin"] = bytes(raw)
        footer.extend(directory)
        footer.extend(offsets)
        footer.extend(struct.pack("<I4s", len(footer), b"LOD1"))
        return footer, pages
