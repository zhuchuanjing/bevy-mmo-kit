# bevy_mmo_render

Post processing, volumetric fog, SSAO, water reflection and offscreen capture.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

World clocks, seasonal weather, celestial sky and ground precipitation live in
[`bevy_mmo_environment`](https://crates.io/crates/bevy_mmo_environment).
Reflection cameras share that crate's environment view marker.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_render = "0.3.0"
```

## Shader paths

The materials reference their WESL by resource path. This crate bundles its own
shaders and registers them as embedded assets, so the defaults work out of the box:

```rust
app.add_plugins(bevy_mmo_render::shaders::ShaderPlugin);
```

Projects that ship their own shaders point the engine at them before the first
material is created:

```rust
bevy_mmo_render::shaders::configure(bevy_mmo_render::shaders::ShaderPaths {
    ..Default::default()
});
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
