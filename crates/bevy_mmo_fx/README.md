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
bevy_mmo_fx = "0.1.7"
```

## Shader paths

The materials reference their WESL by resource path. This crate bundles its own
shaders and registers them as embedded assets, so the defaults work out of the box:

```rust
app.add_plugins(bevy_mmo_fx::shaders::ShaderPlugin);
```

Projects that ship their own shaders point the engine at them before the first
material is created:

```rust
bevy_mmo_fx::shaders::configure(bevy_mmo_fx::shaders::ShaderPaths {
    ..Default::default()
});
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

## Legacy mesh emitters

A mesh can supply the spawn position and normal while a legacy animator drives emission, visibility and growth. Set optional `legacy.burst` to `{"at": 0.25, "count": 32}` for one emission per instance at the given time in seconds. A burst replaces continuous emission, must fit the particle limit and cannot have a repeating period. Optional `legacy.sizeGrow` holds scalar property keys. The relative growth factor accumulates over each particle’s lifetime. Node tracks also accept `scale_axes` with three scalar curves for independently stepped axes.

## Animated glow and particles

Mesh tracks accept four optional component curves in `tint_axes` (RGBA) and two in `offset_axes` (UV). Empty axes retain their material values. Use either `offset_axes` or the existing `u` and `v` tracks. Each instance keeps its own clock and material.

Legacy emitters accept `minSize` and `maxSize` property curves sampled at birth, a `world_orbit` axis vector in radians per second, and `integrate_rate` for animated ellipsoid rates starting at zero. Mesh mode 4 aligns particles to the ground. The glow shader supports additive particles and screen blending (One, OneMinusSrcColor) with either vertex opacity or texture coverage alone. Applications shipping a private shader directory should update `prefab_glow.wesl` together with the crate.

Continuous emitters accept an optional `prewarm` duration in seconds. The first update emits particles over that interval at the initial transform, applying the normal lifetime and capacity rules. Playback then starts with the resulting particles and emission phase. Omitted or zero duration retains a cold start. A positive duration requires finite positive rates and can schedule up to 65,536 emissions at the maximum rate.

`shape: 0` samples positions uniformly inside a sphere of the given `radius`. Initial speed points away from the center by default. Set `random_direction: true` to choose a direction independently of each particle's position.

Cone emitters use shape 4, a disk radius and a cone angle in degrees from 0 to 90.
An optional `speed_limit` pair supplies speed and damping. When `scale_min` is
present, each particle keeps the same random interpolation weight for its lifetime.
