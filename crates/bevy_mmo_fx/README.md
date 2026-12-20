# bevy_mmo_fx

Prefab instantiation, glass and glow materials, particle systems and emitters.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `prefab`、`prefab_glass`、`prefab_glow`、`prefab_particles`、`particle`、`sprite_emitter`、`fountain`.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_fx = "0.1.0"
```

## Shader paths

The materials reference their WESL by resource path. This crate bundles its own
shaders and registers them as embedded assets, so the defaults work out of the box:

```rust
app.add_plugins(bevy_mmo_avatar::shaders::ShaderPlugin);
```

Projects that ship their own shaders point the engine at them before the first
material is created:

```rust
bevy_mmo_avatar::shaders::configure(bevy_mmo_avatar::shaders::ShaderPaths {
    ..Default::default()
});
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

## Legacy mesh emitters

A mesh can supply the spawn position and normal while a legacy animator drives emission, visibility and growth. Set optional `legacy.burst` to `{"at": 0.25, "count": 32}` for one emission per instance at the given time in seconds. A burst replaces continuous emission, must fit the particle limit and cannot have a repeating period. Optional `legacy.sizeGrow` holds scalar property keys. The relative growth factor accumulates over each particle’s lifetime. Node tracks also accept `scale_axes` with three scalar curves for independently stepped axes.
