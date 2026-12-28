"""从 Unity 旧格式主预制体解析层级和循环动画。只按动画组件的相对路径绑定。"""
import math


def vector(value):
    return [value[k] for k in ("xyzw" if "w" in value else "xyz")]


def keys(curve, width):
    def components(x):
        values = [x] if width == 1 else vector(x)
        if len(values) != width or not all(map(math.isfinite, values)):
            raise ValueError(f"动画期望 {width} 个有限分量，实际 {values}")
        return values

    frames = []
    for key in curve["m_Curve"]:
        time = key["time"]
        if not math.isfinite(time) or time < 0 or frames and time <= frames[-1][0]:
            raise ValueError(f"动画关键帧时间无效 {time}")
        frames.append([time, *(components(key[k]) for k in ("value", "inSlope", "outSlope"))])
    if not frames:
        raise ValueError("动画曲线为空")
    return frames


def hierarchy(scene, *, duplicate_names=False):
    bundle = scene.only("AssetBundle")
    main = scene.get(bundle.assets_file, scene.read(bundle)["m_MainAsset"]["asset"])
    if main is None or main.type.name != "GameObject":
        raise ValueError(f"{scene.name} 缺少预制体主物件")
    nodes, components, paths = [], [], {}

    def visit(obj, parent, parent_transform, prefix):
        fields = scene.read(obj)
        path = prefix + (fields["m_Name"],)
        if not duplicate_names and path in paths:
            raise ValueError(f"预制体层级存在重复路径 {path}")
        entries = {}
        for kind, ref in fields["m_Component"]:
            if kind in entries:
                raise ValueError(f"{path} 同类组件 {kind} 需要区分实例")
            comp = scene.get(obj.assets_file, ref)
            if not comp or scene.game_object(comp).path_id != obj.path_id:
                raise ValueError(f"{path} 组件归属错误 {ref}")
            entries[kind] = comp
        transform = entries[4]
        pose = scene.read(transform)
        if pose["m_Father"]["m_PathID"] != parent_transform:
            raise ValueError(f"{path} 父节点与子节点引用冲突")
        index = len(nodes)
        # Unity 用第一个同名子节点解析路径。直接挂在节点上的组件仍按原实例保存。
        paths.setdefault(path, index)
        nodes.append(dict(name=path[-1], id=obj.path_id, parent=parent,
                          position=vector(pose["m_LocalPosition"]), rotation=vector(pose["m_LocalRotation"]),
                          scale=vector(pose["m_LocalScale"])))
        components.append(entries)
        for ref in pose["m_Children"]:
            child = scene.get(transform.assets_file, ref)
            visit(scene.game_object(child), index, transform.path_id, path)

    visit(main, None, 0, ())
    return nodes, components, paths


def animation(scene, *, duplicate_names=False):
    """按组件所在节点索引绑定动画。显式允许同名兄弟时，相对路径逐层解析第一个匹配。"""
    nodes, components, _ = hierarchy(scene, duplicate_names=duplicate_names)
    children = {}
    for index, node in enumerate(nodes):
        children.setdefault((node["parent"], node["name"]), index)

    clips, unbound = [], []
    targets = set()
    for index, owner in enumerate(nodes):
        path = (owner["name"], owner["id"])
        obj = components[index].get(111)
        if obj is None:
            continue
        anim = scene.read(obj)
        if not anim["m_Enabled"] or not anim["m_PlayAutomatically"] or not anim["m_Animation"]["m_PathID"]:
            continue
        clip = scene.get(obj.assets_file, anim["m_Animation"])
        data = scene.read(clip)
        if ((anim["m_WrapMode"] or data["m_WrapMode"]) != 2 or data["m_Compressed"]
                or data["m_CompressedRotationCurves"] or data["m_Events"]):
            raise ValueError(f"{path} 动作 {clip.path_id} 需要核对循环、压缩曲线或事件")
        length = 0.
        for field, label, width in (("Position", "position", 3), ("Rotation", "rotation", 4),
                                    ("Scale", "scale", 3), ("Float", "scalar", 1)):
            for item in data[f"m_{field}Curves"]:
                frames = keys(item["curve"], width)
                length = max(length, frames[-1][0])
                target = index
                for name in filter(None, item["path"].split("/")):
                    target = children.get((target, name))
                    if target is None:
                        break
                channel = label
                if field == "Float":
                    channel = {"_MainTex.offset.x": "u", "_MainTex.offset.y": "v"}.get(item["attribute"])
                    if not channel or item["classID"] != 21:
                        raise ValueError(f"{path} 未支持的材质曲线 {item['attribute']}")
                if target is None:
                    unbound.append(dict(clip=clip.path_id, path=item["path"], channel=channel, keys=frames))
                    continue
                node = nodes[target]
                if (target, channel) in targets:
                    raise ValueError(f"{path} 动作重复修改 {item['path']} 的 {channel}")
                if field == "Float" and 23 not in components[target]:
                    raise ValueError(f"{path} 材质曲线的目标缺少 MeshRenderer")
                targets.add((target, channel))
                track = node.setdefault("track", {"clip": len(clips)})
                if track["clip"] != len(clips):
                    raise ValueError(f"{node['name']} 同时使用多个动画时钟")
                track[channel] = frames
        if length <= 0:
            raise ValueError(f"{path} 动作时长为 {length}")
        clips.append(dict(id=clip.path_id, owner=index, duration=length))
    return dict(nodes=nodes, clips=clips), components, unbound
