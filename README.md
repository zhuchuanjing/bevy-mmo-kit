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

## Bevy versions

Two tracks are published from the same sources:

- **crates.io** — built against the latest stable Bevy release. `cargo add bevy_mmo_core`.
- **`main` branch** — built against Bevy `main`, for projects that track the engine
  upstream.

```toml
# crates.io
[dependencies]
bevy_mmo_core = "0.1"

# Bevy main
[dependencies]
bevy_mmo_core = { git = "https://github.com/zhuchuanjing/bevy-mmo-kit", branch = "main" }
```

## 中文说明

本仓库是把魂三国客户端引擎中可公开的部分拆成独立 crate 发布：地表与植被、角色动作与
换装、界面、粒子、音频、渲染、相机、导航与运行时。引擎侧只保留通用能力，贴图目录、
动作表、外观清单和玩法数值都由调用方提供。

Bevy 版本分两条轨：crates.io 上的稳定版可以直接 `cargo add`；`main` 分支跟随 Bevy 主线。

## License

Licensed under either of

- Apache License, Version 2.0
- MIT license

at your option.
