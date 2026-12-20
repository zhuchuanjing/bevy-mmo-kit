"""旧版人物包的骨架、蒙皮、分件和动作曲线。"""
import struct
from functools import cache
from math import cos, radians, sin
from pathlib import PurePosixPath

import numpy as np
from UnityPy.export.Texture2DConverter import parse_image_data
from UnityPy.helpers.MeshHelper import MeshHandler

from .unity_scene import Scene, vector


class RoleSource:
    def __init__(self, assets, output):
        self.assets = assets
        self.output = output

    @cache
    def resource(self, location):
        parts = PurePosixPath(location.replace("\\", "/")).parts
        if not parts or parts[0].casefold() != "res" or ".." in parts:
            raise ValueError(f"模型资源路径无效：{location}")
        original = self.assets.joinpath(*parts[1:])
        if original.is_file():
            return original
        path = self.assets
        for part in parts[1:]:
            child = path / part
            if not child.exists():
                candidates = [entry for entry in path.iterdir() if entry.name.casefold() == part.casefold()]
                if not candidates:
                    raise FileNotFoundError(f"模型资源缺失：{location}，目录 {path}")
                if len(candidates) != 1:
                    raise ValueError(f"模型资源路径大小写不唯一：{location}")
                child = candidates[0]
            path = child
        return path

    @cache
    def read(self, location, kind="MonoBehaviour"):
        bundle = Scene(self.resource(location))
        return bundle.read(bundle.only(kind))

    @cache
    def skeleton(self, location):
        if not location:
            return [], {}
        scene = Scene(self.resource(location))
        root, = (obj for obj in scene.kinds["Transform"] if not scene.read(obj)["m_Father"]["m_PathID"])
        nodes = []
        paths = {}

        def visit(obj, parent, path):
            data = scene.read(obj)
            index = len(nodes)
            nodes.append({
                "parent": parent,
                "t": vector(data["m_LocalPosition"]),
                "q": vector(data["m_LocalRotation"]),
                "s": vector(data["m_LocalScale"]),
            })
            paths[path.casefold()] = index
            for ref in data["m_Children"]:
                child = scene.get(obj.assets_file, ref)
                name = scene.read(scene.game_object(child))["m_Name"]
                visit(child, index, f"{path}/{name}" if path else name)

        visit(root, None, "")
        return nodes, paths

    @cache
    def clip(self, location, skeleton):
        nodes, paths = self.skeleton(skeleton)
        data = self.read(location, "AnimationClip")
        if data["m_CompressedRotationCurves"]:
            raise ValueError(f"需要解码 压缩旋转曲线：{location}")
        tracks = [{} for _ in nodes]
        for key, kind in (("t", "Position"), ("q", "Rotation"), ("s", "Scale")):
            for curve in data[f"m_{kind}Curves"]:
                index = paths.get(curve["path"].casefold())
                if index is not None:
                    keys = curve["curve"]["m_Curve"]
                    tracks[index][key] = [[frame["time"], *vector(frame["value"])] for frame in keys]
        duration = max(frame[-1][0] for track in tracks for frame in track.values() if frame)
        return {"duration": duration, "tracks": tracks}

    @cache
    def texture(self, location):
        path = self.resource(location)
        scene = Scene(path)
        record = scene.only("Texture2D")
        texture = record.read()
        if hasattr(texture, "image"):
            image = texture.image.convert("RGBA")
        else:
            values = scene.read(record)
            image = parse_image_data(values["image data"], values["m_Width"], values["m_Height"], values["m_TextureFormat"], record.version, record.platform).convert("RGBA")
        name = "_".join(path.relative_to(self.assets).with_suffix("").parts) + ".png"
        image.save(self.output / name, compress_level=1)
        return name

    def mesh_joints(self, location, paths):
        return [self.bone_index(bone, paths, location) for bone in self.read(location)["BonePath"]]

    def bone_index(self, bone, paths, location):
        key = bone.replace("\\", "/").casefold()
        if key in paths:
            return paths[key]
        matches = [idx for path, idx in paths.items() if path.rsplit("/", 1)[-1] == key]
        if len(matches) != 1:
            raise ValueError(f"模型 {location} 的绑定目标 {bone} 对应 {len(matches)} 个节点")
        return matches[0]

    def mesh(self, module, skeleton, slot, mask, layer, mount):
        location = module["MeshPath"]
        bundle = Scene(self.resource(location))
        mesh = bundle.main_mesh(location)
        data = bundle.read(mesh)
        source = mesh.read()
        handler = MeshHandler(source)
        if source.m_VertexData is None:
            # 部分NPC 使用 Unity 3 的显式顶点数组。
            handler.copy_from_mesh()
            if handler.m_IndexBuffer:
                index = struct.Struct("<H" if source.m_Use16BitIndices else "<I")
                handler.m_IndexBuffer = [i for i, in index.iter_unpack(bytes(handler.m_IndexBuffer))]
            handler.decompress_compressed_mesh()
        else:
            handler.process()
        positions, normals, uvs = (handler.m_Vertices, handler.m_Normals, handler.m_UV0)
        if not positions or len(positions) != len(normals) or len(positions) != len(uvs):
            raise ValueError(f"模型顶点与法线或 UV 不一致：{location}")
        _, paths = self.skeleton(skeleton)
        bindings = module["SkinnedMeshBonePath"]
        joints = self.mesh_joints(bindings, paths) if bindings else []
        inverse = [[m[f"e{i}{j}"] for j in range(4) for i in range(4)] for m in data["m_BindPose"]] if bindings else []
        # 普通 MeshRenderer 使用原顶点，旧旗帜网格仍存有未使用的蒙皮数据。
        skin = data["m_Skin"] if bindings else []
        if len(joints) != len(inverse) or (len(skin) != len(positions) if joints else bool(skin)):
            raise ValueError(f"模型的蒙皮索引与绑定矩阵不一致：{location}")
        parent = self.bone_index(mount, paths, location) if mount and not joints else None
        # 蒙皮件由逆绑定矩阵处理原模型朝向。无骨骼分件使用 Unity Euler ZXY。
        # BaseObject 将绑定到武器骨的分件局部变换重置为单位变换。
        if not joints and parent is None:
            x, y, z = (radians(n) for n in vector(module["Rotation"]))
            rx = np.array([[1, 0, 0], [0, cos(x), -sin(x)], [0, sin(x), cos(x)]])
            ry = np.array([[cos(y), 0, sin(y)], [0, 1, 0], [-sin(y), 0, cos(y)]])
            rz = np.array([[cos(z), -sin(z), 0], [sin(z), cos(z), 0], [0, 0, 1]])
            matrix = (ry @ rx @ rz).T
            positions = (np.asarray(positions) @ matrix).tolist()
            normals = (np.asarray(normals) @ matrix).tolist()
        weights = [[v[f"weight[{i}]"] for i in range(4)] for v in skin]
        ids = [[v[f"boneIndex[{i}]"] for i in range(4)] for v in skin]
        sections = list(handler.get_triangles())
        materials = module["Materials"]
        if len(materials) == 1 and len(sections) > 1:
            # 单材质的战士肩甲同时包含外壳和图集上的两块补面。
            sections = [[triangle for section in sections for triangle in section]]
        if len(materials) != len(sections):
            raise ValueError(f"模型 {location} 有 {len(sections)} 个子网格和 {len(materials)} 种材质")
        parts = []
        for material, triangles in zip(materials, sections, strict=True):
            textures = {t["SettingName"]: self.texture(t["TexturePath"]) for t in material["Textures"]}
            parts.append({
                "name": data["m_Name"], "pos": positions, "norm": normals, "uv": uvs,
                "indices": [i for triangle in triangles for i in triangle], "texture": textures["_MainTex"],
                "spec": textures.get("_SpecularMap"), "slot": slot,
                "inv": inverse, "joints": joints, "weights": weights, "joint_ids": ids,
                "parent": parent, "mask": mask, "layer": layer,
            })
        return parts
