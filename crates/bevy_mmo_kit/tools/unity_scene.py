"""读取 UnityWeb 场景和预制体，生成分层光照、静态网格及地表细节。"""
import hashlib
import json
import re
import struct
from collections import Counter, defaultdict
from pathlib import Path

import numpy as np
import UnityPy
from PIL import Image
from UnityPy.helpers.MeshHelper import MeshHandler

from .scenery_bin import encode_batch


def vector(record):
    return list(record.values())


def transform(record):
    x, y, z, w = vector(record["m_LocalRotation"])
    q = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    m = np.eye(4)
    m[:3, :3] = (np.eye(3) + 2 * (w * q + q @ q)) * vector(record["m_LocalScale"])
    m[:3, 3] = vector(record["m_LocalPosition"])
    return m


def image_stack(images, size=None):
    width, height = size or tuple(max(v) for v in zip(*(im.size for im in images)))
    atlas = Image.new("RGBA", (width, height * len(images)))
    for i, im in enumerate(images):
        atlas.paste(im if im.size == (width, height) else im.resize((width, height)), (0, i * height))
    return atlas


def lightmap_stack(images):
    """物件光照按实际高度纵向拼接。窄层只在右侧留空，不能插值数据。"""
    atlas = Image.new("RGBA", (max(layer.width for layer in images), sum(layer.height for layer in images)))
    top = 0
    offsets = []
    for layer in images:
        atlas.paste(layer, (0, top))
        offsets.append(top)
        top += layer.height
    return atlas, offsets


def lightmap_uv(uv, index, layers, atlas, offsets):
    layer = layers[index]
    if layer.width == atlas.width and layer.height * len(layers) == atlas.height and offsets[index] == index * layer.height:
        uv[:, 1] = (index + 1 - uv[:, 1]) / len(layers)
    else:
        uv[:, 0] *= layer.width / atlas.width
        uv[:, 1] = (offsets[index] + layer.height * (1 - uv[:, 1])) / atlas.height


class Scene:
    def __init__(self, scene_file):
        env = UnityPy.load(str(scene_file))
        self.scopes = {}
        self.default_shaders = None
        self.shader_textures = None
        self.shader_types = {}
        self.kinds = defaultdict(list)
        for obj in env.objects:
            self.scopes[obj.assets_file.name.casefold()] = obj.assets_file
            self.kinds[obj.type.name].append(obj)
        self.name = scene_file.stem
        self.stats = Counter()
        self.textures = {}
        self.records = {}
        self.transforms = {}
        self.images = {}
        self.meshes = {}
        self.fx_materials = {}
        self.fx_surfaces = defaultdict(list)

    def read(self, obj):
        index = id(obj)
        if index not in self.records:
            self.records[index] = obj.read_typetree()
        return self.records[index]

    def load_default_shaders(self, path, digest, *, textures=None):
        """只解析已核验补充包中的着色器，不能把版本不同的其他外部对象混入场景。"""
        raw = Path(path).read_bytes()
        actual = hashlib.sha256(raw).hexdigest()
        if actual != digest:
            raise ValueError(f"{path} SHA-256 实际 {actual}，应为 {digest}")
        shaders = {}
        for obj in UnityPy.load(raw).objects:
            if obj.type.name == "Shader":
                if obj.path_id in shaders:
                    raise ValueError(f"{path} 着色器编号重复 {obj.path_id}")
                shaders[obj.path_id] = obj
        if not shaders:
            raise ValueError(f"{path} 未找到着色器")
        self.default_shaders = shaders
        self.shader_textures = textures

    def material_shader(self, material, ref, texture=None):
        shader = self.get(material.assets_file, ref)
        if self.shader_textures is not None and texture not in self.shader_textures:
            return (self.read(shader)["m_Name"] if shader else ""), ""
        if shader is None and self.default_shaders is not None and ref["m_FileID"]:
            external = material.assets_file.externals[ref["m_FileID"] - 1]
            if external.path.casefold() == "library/unity default resources":
                shader = self.default_shaders.get(ref["m_PathID"])
                if shader is None:
                    raise ValueError(f"{self.name} 材质 {material.path_id} 缺外部着色器 {ref}")
                if id(shader) not in self.records:
                    # Unity 4 内置 Shader 尾部与类型树版本不同。只取有长度前缀的名称和脚本。
                    raw = shader.get_raw_data()
                    fields = {}
                    offset = 0
                    for field in ("m_Name", "m_Script"):
                        n, = struct.unpack_from("<I", raw, offset)
                        end = offset + 4 + n
                        if not n or end > len(raw):
                            raise ValueError(f"{shader.path_id} 内置着色器 {field} 长度无效")
                        fields[field] = raw[offset+4:end].decode("utf8")
                        offset = (end + 3) & ~3
                    self.records[id(shader)] = fields
        if shader is None:
            if self.default_shaders is not None:
                raise ValueError(f"{self.name} 材质 {material.path_id} 找不到着色器 {ref}")
            return "", ""
        fields = self.read(shader)
        if self.default_shaders is None:
            return fields["m_Name"], ""
        if id(shader) not in self.shader_types:
            tag = re.search(r'"RenderType"\s*=\s*"([^"]+)"', fields["m_Script"])
            self.shader_types[id(shader)] = tag[1] if tag else ""
        return fields["m_Name"], self.shader_types[id(shader)]

    def get(self, current, ref):
        index = ref["m_FileID"]
        scope = current if index == 0 else self.scopes.get(current.externals[index - 1].name.casefold())
        return scope.objects.get(ref["m_PathID"]) if scope and ref["m_PathID"] else None

    def only(self, kind):
        obj, = self.kinds[kind]
        return obj

    def main_mesh(self, location):
        """单网格保持原路径。多网格分件按 Unity 的资源包主引用选择。"""
        meshes = self.kinds["Mesh"]
        if len(meshes) == 1:
            return meshes[0]
        field = f"{location} AssetBundle.m_MainAsset.asset"
        bundles = self.kinds["AssetBundle"]
        if len(bundles) != 1:
            raise ValueError(f"{field} 需要唯一资源包，实际 {len(bundles)} 个，Mesh {len(meshes)} 个")
        bundle = bundles[0]
        main = self.read(bundle).get("m_MainAsset")
        ref = main.get("asset") if isinstance(main, dict) else None
        if not isinstance(ref, dict) or any(type(ref.get(key)) is not int for key in ("m_FileID", "m_PathID")):
            raise ValueError(f"{field} 缺失或引用字段无效 {ref!r}")
        scope = bundle.assets_file
        if not 0 <= ref["m_FileID"] <= len(scope.externals) or not ref["m_PathID"]:
            raise ValueError(f"{field} 文件编号越界或主引用为空 {ref}")
        obj = self.get(scope, ref)
        if obj is None or obj.type.name != "Mesh":
            kind = obj.type.name if obj is not None else "找不到对象"
            raise ValueError(f"{field} {ref} 需要 Mesh，实际 {kind}")
        return obj

    def game_object(self, obj):
        return self.get(obj.assets_file, self.read(obj)["m_GameObject"])

    def world(self, obj):
        index = id(obj)
        if index in self.transforms:
            return self.transforms[index]
        info = self.read(obj)
        if not self.read(self.game_object(obj))["m_IsActive"]:
            self.transforms[index] = None
            return None
        local = transform(info)
        parent = self.get(obj.assets_file, info["m_Father"])
        prior = self.world(parent) if parent else np.eye(4)
        world = prior @ local if prior is not None else None
        self.transforms[index] = world
        return world

    def pixels(self, obj):
        index = id(obj)
        if index not in self.images:
            self.images[index] = obj.read().image.convert("RGBA")
        return self.images[index]

    def material_texture(self, material, name):
        for key, value in self.read(material)["m_SavedProperties"]["m_TexEnvs"]:
            if key["name"] == name:
                texture = self.get(material.assets_file, value["m_Texture"])
                if texture:
                    return texture, value
        return None

    def lightmaps(self):
        obj = self.only("LightmapSettings")
        return [
            self.pixels(self.get(obj.assets_file, m["m_Lightmap"]))
            for m in self.read(obj)["m_Lightmaps"]
        ]

    def details(self, scope, data, info, elevations, out):
        patches, samples = data["m_PatchCount"], data["m_PatchSamples"]
        layers = data["m_DetailPrototypes"]
        if not layers:
            return
        size = np.asarray(info["size"])
        origin = np.asarray(info["origin"])[[0, 2]]
        density = np.zeros((len(layers), patches, patches, samples, samples), dtype=np.uint16)
        for i, patch in enumerate(data["m_Patches"]):
            ids = patch["layerIndices"]
            if ids:
                density[ids, i // patches, i % patches] = np.reshape(patch["numberOfObjects"], (-1, samples, samples))
        rng = np.random.default_rng(1)
        batches = []
        with (out / "grass.bin").open("wb") as stream:
            for layer, patches_by_layer in zip(layers, density, strict=True):
                if layer["usePrototypeMesh"]:
                    self.stats["待接入地表细节网格"] += int(patches_by_layer.sum())
                    continue
                texture = self.get(scope, layer["prototypeTexture"])
                if not texture:
                    self.stats["缺少地表细节贴图"] += int(patches_by_layer.sum())
                    continue
                grid = patches_by_layer.transpose(0, 2, 1, 3).reshape((patches * samples,) * 2)
                z, x = np.unravel_index(np.repeat(np.arange(grid.size), grid.ravel()), grid.shape)
                n = len(x)
                if not n:
                    continue
                self.pixels(texture).save(out / f"grass-{texture.path_id}.png", compress_level=1)
                fraction = (np.column_stack((x, z)) + rng.random((n, 2))) / len(grid)
                x, z = (fraction * size + origin).T
                u, v = (fraction * (np.asarray(elevations.shape) - 1)).T
                a, b = u.astype(int), v.astype(int)
                du, dv = u - a, v - b
                y = (elevations[a, b] * np.maximum(0, 1 - du - dv)
                     + elevations[a + 1, b] * np.minimum(du, 1 - dv)
                     + elevations[a, b + 1] * np.minimum(dv, 1 - du)
                     + elevations[a + 1, b + 1] * np.maximum(0, du + dv - 1))
                # 有部分层的宽高上下界在导出文件里倒置。
                width = rng.uniform(*sorted((layer["minWidth"], layer["maxWidth"])), n)
                height = rng.uniform(*sorted((layer["minHeight"], layer["maxHeight"])), n)
                angle = rng.uniform(0, np.pi, n)
                dry, healthy = (np.asarray(vector(layer[key])[:3]) for key in ("dryColor", "healthyColor"))
                spread = layer["noiseSpread"]
                mix = 0.5 + 0.25 * (np.sin(x * spread) + np.cos(z * spread))
                color = (dry + (healthy - dry) * mix[:, None]) * vector(data["WavingGrassTint"])[:3]
                blades = np.column_stack((x, y, -z, np.cos(angle) * width / 2, np.sin(angle) * width / 2, height, color ** 2.2))
                chunks = ((fraction * size) // 32).astype(np.int32)
                chunk_id = chunks[:, 0] * (int(size[1] // 32) + 1) + chunks[:, 1]
                self.stats["地表细节草丛"] += n
                for key in np.unique(chunk_id):
                    subset = blades[chunk_id == key]
                    subset.astype("<f4").tofile(stream)
                    batches.append({"texture": texture.path_id, "count": len(subset), "mode": layer["renderMode"]})
        wind = [data["m_WavingGrass" + name] for name in ("Strength", "Amount", "Speed")]
        manifest = {"batches": batches, "wind": wind}
        if "detail_distance" in info:
            manifest["distance"] = info["detail_distance"]
        (out / "grass.json").write_text(json.dumps(manifest, separators=(",", ":")))

    def geometry(self, mesh):
        index = id(mesh)
        if index in self.meshes:
            return self.meshes[index]
        handler = MeshHandler(mesh.read())
        handler.process()
        position = np.asarray(handler.m_Vertices)
        uv = np.asarray(handler.m_UV0) if handler.m_UV0 is not None else np.zeros((len(position), 2))
        uv2 = np.asarray(handler.m_UV1) if handler.m_UV1 is not None else None
        colors = np.asarray(handler.m_Colors) if handler.m_Colors is not None else np.ones((len(position), 4))
        decoded = position, uv, uv2, colors, [np.asarray(t, dtype=np.uint32).reshape(-1, 3) for t in handler.get_triangles()]
        self.meshes[index] = decoded
        return decoded

    def water(self, material, flow):
        data = self.read(material)["m_SavedProperties"]
        colors = {key["name"]: vector(v) for key, v in data["m_Colors"]}
        numbers = {key["name"]: v for key, v in data["m_Floats"]}
        _, main_info = self.material_texture(material, "_MainTex")
        normal, normal_info = self.material_texture(material, "_HeightTex")
        foam, foam_info = self.material_texture(material, "_FoamTex")
        self.textures.update((texture.path_id, texture) for texture in (normal, foam))
        return {
            "normal": normal.path_id,
            "foam": foam.path_id,
            "params": [
                [*vector(main_info["m_Scale"]), *vector(normal_info["m_Scale"])],
                [*vector(foam_info["m_Scale"]), *flow],
                colors["_TintColor"], colors["_HorizonColor"], colors["_SpecColor"],
                colors["_RefrColor"], colors["WaveSpeed"],
                [numbers[k] for k in ("_FresnelPower", "_WaveScale", "_Speed", "_Shininess")],
                [numbers[k] for k in ("_InvFade", "_InvFadeFoam", "_Ambient", "_ColorTextureOverlay")],
                [numbers[k] for k in ("_Displacement", "_DisplacementTiling", "_Refractivity", "_ReflDistort")],
                [numbers["_RefrDistort"], numbers["_CubeFar"], 1., 0.],
            ],
        }

    def particle_material(self, material):
        key = id(material)
        if key in self.fx_materials:
            return key
        fields = self.read(material)
        shader = self.get(material.assets_file, fields["m_Shader"])
        name = self.read(shader)["m_Name"] if shader else ""
        if name not in ("ParticleMyAlphaBlend", "ParticleAddSoftMulColor"):
            return None
        source = self.material_texture(material, "_MainTex")
        if source is None:
            raise ValueError(f"粒子材质 {fields['m_Name']} 缺少主贴图")
        texture, tex = source
        colors = {k["name"]: vector(v) for k, v in fields["m_SavedProperties"]["m_Colors"]}
        numbers = {k["name"]: v for k, v in fields["m_SavedProperties"]["m_Floats"]}
        soft = name == "ParticleAddSoftMulColor"
        self.fx_materials[key] = texture, dict(
            soft=soft,
            tint=colors.get("_MainColor", [1., 1., 1., 1.]) if soft else [c * 2 for c in colors.get("_TintColor", [.5] * 4)],
            inv_fade=numbers.get("_InvFade", 1.),
            scale=vector(tex["m_Scale"]),
            offset=vector(tex["m_Offset"]),
        )
        return key

    def scenery(self, out, lightmaps):
        filters = {id(self.game_object(obj)): obj for obj in self.kinds["MeshFilter"]}
        batches = defaultdict(list)
        waters = {}
        flows, falls = {}, {}
        for behaviour in self.kinds["MonoBehaviour"]:
            data = self.read(behaviour)
            if "scrollSpeedX" in data and "scrollSpeedY" in data:
                flows[id(self.game_object(behaviour))] = (data["scrollSpeedX"], -data["scrollSpeedY"])
            if "fallingSpeed" in data:
                falls[id(self.game_object(behaviour))] = data["fallingSpeed"]
        light_atlas, light_offsets = lightmap_stack(lightmaps)
        light_atlas.save(out / "prop_light.png", compress_level=1)
        for renderer in self.kinds["MeshRenderer"]:
            obj = self.game_object(renderer)
            data = self.read(renderer)
            if not data["m_Enabled"] or self.read(obj)["m_Layer"] == 2 or id(obj) not in filters:
                continue
            t = self.get(obj.assets_file, self.read(obj)["m_Component"][0][1])
            pose = self.world(t)
            if pose is None:
                continue
            mesh_filter = filters[id(obj)]
            mesh_ref = self.read(mesh_filter)["m_Mesh"]
            mesh = self.get(mesh_filter.assets_file, mesh_ref)
            if not mesh:
                self.stats["外部网格未随场景打包"] += 1
                continue
            position, uv, uv2, colors, sections = self.geometry(mesh)
            rgb = colors[:, :3]
            subset = data["m_SubsetIndices"]
            candidates = subset or range(len(sections))
            if len(candidates) != len(data["m_Materials"]):
                self.stats["子网格与材质数量不符"] += 1
                continue
            # 根级静态合批的顶点已在世界坐标，不重复叠加原对象变换。
            if subset:
                root = self.get(renderer.assets_file, data["m_StaticBatchRoot"])
                pose = self.world(root) if root else np.eye(4)
            for section, ref in zip(candidates, data["m_Materials"], strict=True):
                material = self.get(renderer.assets_file, ref)
                if not material or not sections[section].size:
                    self.stats["材质未随场景打包"] += 1
                    continue
                main = self.material_texture(material, "_MainTex")
                mat = self.read(material)
                name, render_type = self.material_shader(material, mat["m_Shader"], main[0].path_id if main else None)
                if not main:
                    self.stats["原始材质无主贴图 " + name] += 1
                    continue
                is_water = name == "WaterShader" and id(obj) in flows
                is_effect = name == "ParticleAddSoftMulColor" and id(obj) in falls
                if not is_water and not is_effect and any(key in name.lower() for key in ("water", "particle", "glow", "glass", "vertexcolor_alpha")):
                    self.stats["专用特效待接入 " + name] += 1
                    continue
                tex, texinfo = main
                v, index = np.unique(sections[section].ravel(), return_inverse=True)
                pos = position[v] @ pose[:3, :3].T + pose[:3, 3]
                pos[:, 2] *= -1
                center = np.floor(pos.mean(axis=0)[[0, 2]] / 32).astype(int)
                if is_effect:
                    material_id = self.particle_material(material)
                    vertices = np.column_stack((pos, uv[v], colors[v]))
                    self.fx_surfaces[material_id, falls[id(obj)], *center].append((vertices, index))
                    continue
                self.textures[tex.path_id] = tex
                coords = uv[v] * vector(texinfo["m_Scale"]) + vector(texinfo["m_Offset"])
                coords[:, 1] = 1 - coords[:, 1]
                light_uv = np.full((len(v), 2), -1.0)
                lightmap = data["m_LightmapIndex"]
                if lightmap < len(lightmaps) and uv2 is not None:
                    sx, sy, ox, oy = vector(data["m_LightmapTilingOffset"])
                    light_uv = uv2[v] * [sx, sy] + [ox, oy]
                    lightmap_uv(light_uv, lightmap, lightmaps, light_atlas, light_offsets)
                props = mat["m_SavedProperties"]
                color = {key["name"]: vector(value) for key, value in props["m_Colors"]}.get("_Color", [1, 1, 1, 1])
                mode = "mask" if any(word in name.lower() for word in ("tree", "leaf", "cutout")) else "opaque"
                water_id = 0
                if is_water:
                    mode = "water"
                    water_id = len(waters) + 1
                    waters[water_id] = self.water(material, flows[id(obj)])
                    # Unity 给缺失的 TEXCOORD1 传零值。该位置只驱动泡沫贴图。
                    coords, light_uv = uv[v], uv2[v] if uv2 is not None else np.zeros_like(uv[v])
                elif id(obj) in falls:
                    mode = "waterfall"
                    light_uv[:] = [-2, falls[id(obj)]]
                vertices = np.column_stack((pos, coords, light_uv, np.clip(rgb[v] * color[:3], 0.0, 2.0) ** 2.2))
                if is_water:
                    vertices[:, 7] = np.linalg.norm(position[v][:, [2, 1]] + rgb[v, :2] - 0.5, axis=1)
                    vertices[:, 8] = np.linalg.norm(pose[:3, 1])
                # Bevy 读取器统一翻转 Unity 绕序，负缩放对象先恢复其源绕序。
                if np.linalg.det(pose[:3, :3]) < 0:
                    index = index.reshape(-1, 3)[:, [0, 2, 1]].ravel()
                # 相同纹理在不同材质下可使用不同阈值。未加载补充包的旧地图保持原批次。
                identity = ()
                if self.default_shaders is not None and (self.shader_textures is None or tex.path_id in self.shader_textures):
                    cutoff = None
                    if render_type in ("TransparentCutout", "TreeTransparentCutout"):
                        mode = "mask"
                    elif render_type == "Transparent":
                        mode = "blend"
                    elif render_type == "Opaque":
                        mode = "opaque"
                    if mode == "mask":
                        cutoff = next((v for k, v in props["m_Floats"] if k["name"] == "_Cutoff"), None)
                        if cutoff is None or not 0 <= cutoff <= 1:
                            raise ValueError(f"{self.name} 材质 {material.path_id} {name} 的 _Cutoff 为 {cutoff}")
                    identity = (material.assets_file.name, material.path_id, name, cutoff)
                batches[tex.path_id, mode, *center, water_id, identity].append((vertices, index))
                self.stats[mode] += 1

        manifest = []
        with (out / "scenery.bin").open("wb") as file:
            for (tex, mode, _, _, water_id, identity), pieces in sorted(batches.items()):
                n = 0
                indices = []
                vertices = []
                for block, index in pieces:
                    vertices.append(block)
                    indices.append(index + n)
                    n += len(block)
                flattened = np.concatenate(indices).astype("<u4")
                # 顶点色按批量化到 u16，其余顶点属性保持 f32。
                file.write(encode_batch(np.concatenate(vertices).astype("<f4"), flattened))
                batch = {"texture": tex, "mode": mode, "vertices": n, "indices": len(flattened)}
                if identity:
                    scope, number, shader, cutoff = identity
                    batch.update(scope=scope, material=number, shader=shader)
                    if cutoff is not None:
                        batch["cutoff"] = cutoff
                if water_id:
                    batch["water"] = waters[water_id]
                manifest.append(batch)
        for tex, obj in self.textures.items():
            self.pixels(obj).save(out / f"{tex}.png", compress_level=1)
        return manifest
