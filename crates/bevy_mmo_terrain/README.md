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
bevy_mmo_terrain = "0.1"
```

## Shader paths

The materials reference their WESL by resource path. `bevy_mmo_terrain` bundles its
own shaders and registers them as embedded assets, so the defaults work out of the
box:

```rust
app.add_plugins(bevy_mmo_terrain::shaders::TerrainShaderPlugin);
```

Projects that ship their own shaders point the engine at them before the first
material is created:

```rust
bevy_mmo_terrain::shaders::configure(bevy_mmo_terrain::shaders::ShaderPaths {
    surface: "my_assets/surface.wesl",
    ..Default::default()
});
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
