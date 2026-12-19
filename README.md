# bevy-mmo-kit

Reusable [Bevy](https://bevy.org) extensions extracted from the client engine of
**Jiang Hun Three Kingdoms** (将魂三国), a long-running 3D MMORPG.

The crates here cover the engine side of a large-scale client: terrain and vegetation,
character animation and avatar assembly, UI atlases, particles, audio, camera work,
navigation, and the runtime plumbing around them. Every crate keeps game-specific rules
— resource locations, action tables, appearance lists, gameplay numbers — on the caller
side.

## Crates

| Crate | What it covers |
| --- | --- |
| `bevy_mmo_core` | ASTC / BC7 texture loading, mip generation, keyframe curve sampling |
| `bevy_mmo_terrain` | Height fields, layered terrain, scenery batching, grass, scene assembly |
| `bevy_mmo_avatar` | Skinned characters, pose blending, toon ramps, in-window model previews |
| `bevy_mmo_fx` | Prefab instantiation, particle systems, glass and glow materials |
| `bevy_mmo_ui` | Atlas slicing, UI markup interpretation, widget skins, IME bridge |
| `bevy_mmo_audio` | UnityWeb audio extraction, playback layers, scene music state machine |
| `bevy_mmo_render` | Post processing, volumetric fog, water reflections, sky and weather |
| `bevy_mmo_camera` | Orbit camera, follow logic, occlusion probes |
| `bevy_mmo_nav` | Ground height and blocking queries, detour cache, pathfinding bridge |
| `bevy_mmo_net` | Binary frame transport, async requests, web entry bridge, native bootstrap |

## Releases

This repository is the source for the `bevy_mmo_*` crates. Engine changes land here
and are released to crates.io. The crates currently use Bevy 0.20.

```toml
[dependencies]
bevy_mmo_core = "0.1"
```

## 中文说明

本仓库是把魂三国客户端引擎中可公开的部分拆成独立 crate 发布：地表与植被、角色动作与
换装、界面、粒子、音频、渲染、相机、导航与运行时。引擎侧只保留通用能力，贴图目录、
动作表、外观清单和玩法数值都由调用方提供。

引擎改动在本仓库提交，并发布到 crates.io。当前发布版使用 Bevy 0.20。

## License

Licensed under either of

- Apache License, Version 2.0
- MIT license

at your option.
