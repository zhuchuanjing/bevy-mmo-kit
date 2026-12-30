# bevy_mmo_terrain

Height fields, layered terrain, scenery batching, grass, scene assembly.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `terrain`、`scenery`、`grass`、`layers`、`surface`、`micro`、`scene`、`scene_pack`、`collision`、`gate_anim`、`gate_frames`、`grid`、`river`、`shaders`.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_terrain = "0.1.10"
```

Enable `ground-weather` and install `bevy_mmo_environment::shaders::ShaderPlugin`
for wet ground, puddle ripples and snow cover on terrain, foliage and scenery. Use
`EnvironmentFrame::ground_material` to supply the same ground state to terrain
materials. `scene::scenery_snow` applies the same simulated snow level to grass
tips, tree crowns and upward-facing scenery. The shared linear `SnowMask`
modulates grain and coverage while each material keeps its own alpha and maps.

## Mesh floors

For a floor built from scenery meshes, set `"mesh_ground": true` and `"scales": []`
in the scene manifest. Supply the height field, scenery batches, geometry and prop
lightmap. Online packs still require walls and support surfaces. Check
`ScenePack::mesh_ground()` before creating a layered terrain material. The default
format continues to require one to sixteen layers, weights and ground lighting.

## License

With `ground-weather`, initialize `bevy_mmo_environment::roof::WeatherRoof` and register `scene::bind_weather_roof` in `PostUpdate` before `bevy::asset::AssetEventSystems`. Use `Sources::static_mesh` to pass roof surfaces to the builder. The ground, scenery and character shaders use this map to keep surfaces under cover dry and add warm light indoors at night. Set unused material fields `roof_grid` and `roof` to `Vec4::ZERO` and `None`.

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

### Gate collision switches

A moving gate can share its cells with a separately toggled obstacle. Add a
`switch` with a state `index` outside the primary gate range and an `objects`
array of unique collider IDs. Each open and close frame then requires a
`combined` record containing `flags`, `walls` and `support` sampled with that
obstacle enabled. Both records use the same cell order and animation pose.
Only state 1 enables the obstacle. Changing it preserves the current frame,
including a paused frame. The active collider IDs return the identity pose
for camera meshes already expressed in world space.

Each primary gate still owns a disjoint set of cells. Include all cells
that change in either configuration. Bake the static geometry removal list
over both configurations. Existing gates omit both optional fields.

### Overlapping gate animations

Leave independent cells in their own gates. Move each shared cell into exactly
one optional top-level `overlaps` group and bake its flags against the actual
combined collision geometry. Each group declares:

- `tracks` with two or more distinct, ascending gate indices.
- `cells` and the corresponding hex `base` bytes from the scene's static grid.
- One `axes` array per track, with one zero-based pose index for every close
  frame followed by every open frame. Frames that affect the group identically
  can share a pose index. Each axis uses contiguous indices starting at zero.
- `states` with the complete Cartesian product of the axes, in row-major
  order. Every entry indexes a row in `palette`, which contains one hex flag
  byte per cell for that pose combination.
- Optional `geometry` with one `[walls, support]` pair per palette row. Each
  entry contains the byte offset and length in the shared geometry file.
  Store geometry that depends on multiple gates in these rows. Allow an empty
  `cells` array for a group that only changes geometry.

Neither the order of activation nor the playback speed of one gate determines
the other gate's pose. The client applies the group to the grid used by path
queries after updating the member animations. The managed server derives the
same pose indices from its clock and can start multiple gates atomically with
`ChangeGates`. Keep geometry that depends on a single gate in that gate's
frames. Include all replaced geometry in the scene's static removal list.
An animated gate that uses the older binary `switch` format cannot also be a
member of an overlap group.

## Route replay

Run `cargo run --release -p bevy_mmo_terrain --example route_replay -- queries.txt paths.bin 5` with one request per line. Separate these eight fields with spaces.

```text
grid-file directed start-x start-z target-x target-z range corner-clearance
```

Grid paths are relative to the query file. Set `directed` to 0 for the player grid or 1 for directional portals. Coordinates and distances are in metres. The example loads all grids once, warms up once, then measures each query in the supplied order. Compare the output files byte for byte across builds. Each request writes a little-endian u32 node count followed by the returned pairs of little-endian f32 coordinates, including zero-length paths.

### Foliage interaction

Call `grass::Contacts::update` after movement, using world-space foot positions and horizontal facing directions. The closest eight bodies within 24 metres of the focus affect grass and low foliage. Mounted bodies have a longer and wider contact region. The grass shader keeps blade roots fixed and applies the same displacement to the colour, depth and shadow passes, including the previous position for motion vectors.

### Camera clearance

`scene::spawn_props` and `scene::spawn_props_with_batching` build a new `scene::Sight` resource from the indexed static geometry each time a scene loads. Use `Sight::clearance(center, eye)` to query the usable length of a camera arm. The test considers both sides of a triangle. Dynamic doors, the terrain and player movement still use their own collision data. For a complete follow camera, use `bevy_mmo_kit::trail::Framing::place` after the ordinary camera probe and interpolation.

Call `Contacts::protect_view(eye, mounted)` immediately before `Contacts::update` each frame to part grass along the main camera's line of sight. Pass the final camera position and the local character's mount state. The camera adjustment only affects the matching view. Physical contact still affects the shadow and reflection views.

### 运行包地面数据

`height_field::decode` 读取小端 f32 原件、HGT1 和 HGT2。当前转换器生成无损 HGT2，避免浮点偏移使射线命中另一层。头由四个 FF、ASCII 标识、两维 u32 和字典长度 u32 构成。字典保留原始 f32 位，后面是索引差分的全部低字节、全部高字节。从零开始按 u16 回绕累加，字典最多 65536 项。可通过 `ScenePack::load_with_heights` 与 `spawn_shared_terrain_chunks` 共享同一份高度。

`Models::read` 同时读取 44 字节原始支撑记录和 SRF1。后者以四个 FF 和 ASCII 标识开头，跟随格数、三角形数、高度数三个 u32，再存原始三角形与 f32 高度字典。每段以 u32 起始格、u16 三角形号、u8 高度页号和 u8 控制字开头。低六位是连续格数，高两位 0、1、2 分别表示逐格 u16、重复 u16、连续 u16 的起始值。每页有 65536 个高度。控制字为零时读取一个 f32，供机关按原记录精确移除。机关帧格式不变。转换器位于 bevy_mmo_kit 的 tools/map_geometry.py。
