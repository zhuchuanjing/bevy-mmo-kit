# bevy-mmo-kit

Reusable [Bevy](https://bevy.org) 0.20 extensions for 3D games, extracted from the engine of **Jiang Hun Three Kingdoms** (将魂三国), a long-running 3D MMORPG. The crates cover world environment, scene rendering, character animation, UI, audio, navigation and client networking.

![Wolong Village in game, with riverside vegetation, layered terrain and water reflections](https://github.com/user-attachments/assets/1415fa81-cdba-4bee-ad6f-a166ea55f083)

*Wolong Village (卧龙村) in the Bevy client of Jiang Hun Three Kingdoms Classic.*

## Offline demo

Run `cargo run --release -p bevy_mmo_demo` to visit [Wolong Village / 卧龙村](bevy_mmo_demo). The three-minute tour follows the original quest destinations on foot and on horseback, with regional game music, dynamic weather, responsive foliage and a 10× clock between time-of-day cuts. All assets ship with the project. No game server is needed.

![The character running through Wolong Village with the live minimap and quest tracker](docs/images/wolong-hud.png)

Press **4** to follow the runner or **9** to ride through the village. The map tracks the character and the quest panel shows the remaining path distance. Press **U** to change when the interface appears.

## Weather showcase

![Snow in Wolong Village, with white drifts on the stone road and snow caught on branches](docs/images/weather/wolong-snow.png)

Snow collects on the road, branches, and roofs in different patterns. The ground stays wet or snowy after precipitation ends, and players joining the same map see the same accumulation.

[Read how we implemented weather and snow](docs/weather-and-snow.md) · [Clear-weather comparison](docs/images/weather/wolong-clear.png) · [Snow on branches and eaves](docs/images/weather/wolong-snow-roof.png)

## Gameplay showcase

**22 seconds of in-game footage** showing the follow camera, character animation and live changes to outfits and weapons.

https://github.com/user-attachments/assets/24034ec6-c414-444c-a1a0-d4509a3d7a43

[Watch the clip on Bilibili](https://www.bilibili.com/video/BV1SPUVzoEdt/)

| Skinned avatar and weapon attachments | Atlas-based equipment UI |
| :---: | :---: |
| ![An armored character holding a polearm in Wolong Village](https://github.com/user-attachments/assets/083ff73b-72de-4087-ba98-94422a284ff9) | ![The equipment and character stats panels open over the game world](https://github.com/user-attachments/assets/1b917904-8f2f-42e6-9d21-5799b09d243b) |

## Engine capabilities

| Crate | Capabilities | API docs |
| --- | --- | --- |
| [`bevy_mmo_terrain`](crates/bevy_mmo_terrain) | Chunked heightfields with up to 12 terrain layers, baked lightmaps, scenery batching, wind-driven vegetation, model support surfaces and animated gates | [docs.rs](https://docs.rs/bevy_mmo_terrain) |
| [`bevy_mmo_render`](crates/bevy_mmo_render) | Water with planar reflections, volumetric fog, post processing and native offscreen capture | [docs.rs](https://docs.rs/bevy_mmo_render) |
| [`bevy_mmo_environment`](crates/bevy_mmo_environment) | World clock, seasonal weather, Sun, Moon and stars, skyboxes, rain and snow, wet ground and snow cover | [docs.rs](https://docs.rs/bevy_mmo_environment) |
| [`bevy_mmo_avatar`](crates/bevy_mmo_avatar) | Skeletal skinning, pose sampling and blending, avatar assembly and attachments, toon shading, outlines and in-UI model previews | [docs.rs](https://docs.rs/bevy_mmo_avatar) |
| [`bevy_mmo_fx`](crates/bevy_mmo_fx) | Hierarchical effect prefabs, animated UVs, glass and emissive materials, and mesh, sprite and bone-attached particle emitters | [docs.rs](https://docs.rs/bevy_mmo_fx) |
| [`bevy_mmo_ui`](crates/bevy_mmo_ui) | Atlas-backed Bevy UI, nine-slice widgets, separate alpha textures, animated skins, layout metadata and browser IME handling | [docs.rs](https://docs.rs/bevy_mmo_ui) |
| [`bevy_mmo_audio`](crates/bevy_mmo_audio) | UnityWeb audio extraction, playback layers and scene music transitions | [docs.rs](https://docs.rs/bevy_mmo_audio) |
| [`bevy_mmo_camera`](crates/bevy_mmo_camera) | Orbit and follow cameras, camera occlusion probes and view markers | [docs.rs](https://docs.rs/bevy_mmo_camera) |
| [`bevy_mmo_nav`](crates/bevy_mmo_nav) | Walkable ground height and obstacle queries, detour caching and a pathfinding interface | [docs.rs](https://docs.rs/bevy_mmo_nav) |
| [`bevy_mmo_net`](crates/bevy_mmo_net) | Binary WebSocket transport on desktop and the web, request tracking, native app setup and browser integration | [docs.rs](https://docs.rs/bevy_mmo_net) |
| [`bevy_mmo_core`](crates/bevy_mmo_core) | ASTC 4×4 and BC7 texture loading, linear data textures, mip generation and keyframe curve sampling | [docs.rs](https://docs.rs/bevy_mmo_core) |

## Integrated runtime

[`bevy_mmo_kit`](crates/bevy_mmo_kit) provides the plugin exports, embedded shaders, browser modules, managed server components, shared navigation ABI and Python converters. Applications supply their protocol, authentication, world data and rules. The 0.2 network and UI browser bindings expect `globalThis.bevy_mmo`.

## Getting started

Add the crates you need to a Bevy 0.20 project. This command adds the terrain and rendering crates.

```sh
cargo add bevy_mmo_terrain@0.1 bevy_mmo_render@0.3
```

For Wasm, use the render crate’s `webgpu-web` or `webgl-web` feature to match your separate WebGPU or WebGL2 build. The game launcher selects a build and an ASTC or BC7 texture pack using the device’s actual capabilities. Applications supply their own assets, layouts, protocol messages and gameplay rules.

## 中文说明

这套扩展源于《将魂三国》客户端引擎，由 11 个独立模块和统一接入包 `bevy_mmo_kit` 组成，使用 Bevy 0.20。上面的截图和视频均来自经典版卧龙村实机。[天气与积雪实现](docs/weather-and-snow.md)附有晴雪同机位对照和屋檐近景，介绍服务端如何同步积雪，以及着色器如何让石板路、枝叶和屋面形成不同的雪层。

## License

The source code is licensed under either [Apache License, Version 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.

The [Wolong Village demo assets](bevy_mmo_demo/assets/LICENSE.md) are licensed separately under CC BY 4.0.
