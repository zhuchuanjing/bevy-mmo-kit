"""按地形三角面和模型计算半米格阻挡，材质用途由游戏指定。"""
import json
from pathlib import Path
import struct
import subprocess
import tempfile
from xml.etree import ElementTree as ET
import numpy as np

RASTER = Path(__file__).with_name("mesh_blocking.rs")


def write(path, raw):
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_file() and path.read_bytes() == raw:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(raw)
    Path(f.name).replace(path)


def nodes(row, field):
    return ET.fromstring(row[field].replace(r"#\r#\n", "")).findall("node")


def scene_height(scene, *, vertical_scale=1.):
    obj = scene.only("TerrainCollider")
    go = scene.game_object(obj)
    pose = scene.world(scene.get(go.assets_file, scene.read(go)["m_Component"][0][1]))
    h = scene.read(scene.get(obj.assets_file, scene.read(obj)["m_TerrainData"]))[
        "m_Heightmap"
    ]
    grid = np.asarray(h["m_Heights"], np.float32).reshape(h["m_Width"], h["m_Height"])
    grid = grid * (h["m_Scale"]["y"] / 32767) + pose[1, 3]
    size = [(n - 1) * h["m_Scale"][k] for n, k in zip(grid.shape, "xz")]
    origin = pose[[0, 2], 3]
    expected = np.eye(3)
    if np.isclose(pose[1, 1], vertical_scale):
        expected[1, 1] = pose[1, 1]
    if not np.allclose(pose[:3, :3], expected) or min(size) <= 0:
        raise ValueError("地表变换或尺寸无效")
    return grid, size, origin


def terrain(scene, shape, live, *, heights=None):
    size = np.array(shape) / 2
    origin = [0, 0]
    if live:
        info = json.loads((live / "map.json").read_text())
        # height.bin 已包含世界高度。不能重复叠加。
        xyz = info.get("origin", [0, 0, 0])
        if (tuple(info.get("size", [900, 900])) != tuple(n / 2 for n in shape)
                or len(xyz) != 3 or not np.isfinite(xyz).all() or xyz[0] or xyz[2]):
            raise ValueError("当前地表尺寸或原点与地图表不符")
        grid = np.fromfile(live / "height.bin", "<f4").reshape(
            info.get("grid", [513, 513])
        )
    else:
        grid, size, origin = heights if heights is not None else scene_height(scene)
    if not np.isfinite(grid).all():
        raise ValueError("地表存在非有限高度")
    # 与 Bevy 的地形三角划分一致，在半米格中心采样。
    a, b = [
        ((np.arange(n, dtype=np.float32) + 0.5) * 0.5 - o) * ((m - 1) / length)
        for n, m, o, length in zip(shape, grid.shape, origin, size)
    ]
    inside = ((a >= 0) & (a <= grid.shape[0] - 1))[:, None] & (
        (b >= 0) & (b <= grid.shape[1] - 1)
    )
    a, b = [np.clip(v, 0, n - 1.0001) for v, n in zip((a, b), grid.shape)]
    x, z = a[:, None].astype(int), b.astype(int)
    u, v = a[:, None] % 1, b % 1
    upper = (u + v > 1).astype(int)
    sx = (grid[x + 1, z + upper] - grid[x, z + upper]) * ((grid.shape[0] - 1) / size[0])
    sz = (grid[x + upper, z + 1] - grid[x + upper, z]) * ((grid.shape[1] - 1) / size[1])
    # 与可站立的模型面采用同一法线阈值。桥下的陡岸允许由桥面覆盖。
    slope = sx * sx + sz * sz > 1 / 0.65**2 - 1
    return (
        inside,
        slope,
        (
            grid[x, z] * np.maximum(1 - u - v, 0)
            + grid[x + 1, z] * np.minimum(u, 1 - v)
            + grid[x, z + 1] * np.minimum(v, 1 - u)
            + grid[x + 1, z + 1] * np.maximum(u + v - 1, 0)
        ),
    )


def primitive(mesh_id):
    # Unity 内置资源 10202、10209 的本地半尺寸分别为 (0.5,0.5,0.5)、(5,0,5)。
    if mesh_id == 10209:
        return np.array([[-5, 0, -5], [-5, 0, 5], [5, 0, 5], [5, 0, -5]])[
            [[0, 1, 2], [0, 2, 3]]
        ]
    vertices = np.array(
        [[x, y, z] for x in (-0.5, 0.5) for y in (-0.5, 0.5) for z in (-0.5, 0.5)]
    )
    sides = [
        [0, 1, 3, 2],
        [4, 6, 7, 5],
        [0, 4, 5, 1],
        [2, 3, 7, 6],
        [0, 2, 6, 4],
        [1, 5, 7, 3],
    ]
    return vertices[np.array(sides)[:, [0, 1, 2, 0, 2, 3]].reshape(-1, 3)]


def transformed(triangles, pose):
    tri = triangles @ pose[:3, :3].T + pose[:3, 3]
    tri[:, :, 2] *= -1
    if np.linalg.det(pose[:3, :3]) < 0:
        tri = tri[:, [0, 2, 1]]
    return tri.astype("f4")


def archived_faces(scene, classify):
    filters = {id(scene.game_object(o)): o for o in scene.kinds["MeshFilter"]}
    for renderer in scene.kinds["MeshRenderer"]:
        obj = scene.game_object(renderer)
        go = scene.read(obj)
        data = scene.read(renderer)
        filt = filters.get(id(obj))
        if not data["m_Enabled"] or go["m_Layer"] == 2 or not filt:
            continue
        pose = scene.world(scene.get(obj.assets_file, go["m_Component"][0][1]))
        if pose is None:
            continue
        ref = scene.read(filt)["m_Mesh"]
        mesh = scene.get(filt.assets_file, ref)
        if not mesh:
            scope = ref["m_FileID"]
            key = ref["m_PathID"]
            if not key:
                scene.stats["空网格"] += 1
            elif (
                scope
                and filt.assets_file.externals[scope - 1].name.casefold()
                == "unity default resources"
                and key in (10202, 10209)
            ):
                scene.stats["内置网格"] += 1
                yield False, transformed(primitive(key), pose)
            else:
                scene.stats["未打包网格"] += 1
            continue
        position, _, _, _, parts = scene.geometry(mesh)
        subset = data.get("m_SubsetIndices")
        if subset:
            root = scene.get(renderer.assets_file, data["m_StaticBatchRoot"])
            pose = scene.world(root) if root else np.eye(4)
        for i, ref in zip(subset or range(len(parts)), data["m_Materials"]):
            material = scene.get(renderer.assets_file, ref)
            if not material or not parts[i].size:
                continue
            shader = scene.get(material.assets_file, scene.read(material)["m_Shader"])
            name = scene.read(shader)["m_Name"].lower() if shader else ""
            yield from classify(scene.name, go["m_Name"], scene.read(material)["m_Name"], name,
                                transformed(position[parts[i]], pose))


def rasterize(
    name,
    shape,
    raster,
    terrain_data,
    batches,
    scene,
    export_meshes,
    seal_border=False,
    suspended=False,
):
    inside, slope, floor = terrain_data
    floor[~inside] = np.nan
    total = 0
    water = 0
    # 悬空副本的底板没有可行走地面，只使用实际模型支撑。
    if suspended:
        floor[:] = np.nan
    # 离线流中的三角面分为实体、水面、独立平台。独立平台已经包含在实体中。
    with tempfile.TemporaryFile() as stream:
        stream.write(struct.pack("<III", *shape, int(export_meshes)))
        stream.write(floor.astype("<f4").tobytes())
        stream.write(slope.tobytes())
        for kind, faces in batches:
            if not len(faces):
                continue
            if not np.isfinite(faces).all():
                raise ValueError(f"{name} 存在非有限顶点")
            total += len(faces) if kind not in (2, 4) else 0
            water += len(faces) if kind in (1, 3) else 0
            stream.write(struct.pack("<II", len(faces), kind))
            stream.write(faces.astype("<f4", copy=False).tobytes())
        stream.write(bytes(4))
        stream.seek(0)
        result = subprocess.run(
            [raster], stdin=stream, stdout=subprocess.PIPE, check=True
        ).stdout
    flags = np.frombuffer(result, "u1", floor.size).reshape(shape).copy()
    if seal_border:
        flags[0, :] = flags[:, 0] = flags[-2:, :] = flags[:, -2:] = 0
    (count,) = struct.unpack_from("<I", result, floor.size)
    start = floor.size + 4
    end = start + 36 * count
    if end > len(result) or (len(result) - end) % 44:
        raise ValueError(f"{name} 阻挡输出长度错误，实际 {len(result)}")
    return (
        flags,
        inside,
        result[start:end],
        result[end:],
        {
            "scene": name,
            "size": [n // 2 for n in shape],
            "triangles": total,
            "water": water,
            "walls": count,
            "outside": int((~inside).sum()),
            "support": (len(result) - end) // 44,
            "builtin": scene.stats["内置网格"] if scene else 0,
            "empty": scene.stats["空网格"] if scene else 0,
            "missing": scene.stats["未打包网格"] if scene else 0,
        },
    )
