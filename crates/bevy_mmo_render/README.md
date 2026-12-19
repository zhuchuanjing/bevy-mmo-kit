# bevy_mmo_render

Post processing, volumetric fog, SSAO, water reflection, world weather and offscreen capture.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules include `environment` for validating and interpolating server snapshots,
`world_environment` for the procedural sky and rain, and `sky_fog` for the scene's
skybox and regional fog.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_render = "0.2.3"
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

## Authoritative simulation on .NET

The same crate archive includes the C# files under `managed/`. Compile them into
the authoritative service. `WorldClock` samples a supplied clock anchor and
rate, `WeatherPlan` selects seasonal weather from the supplied climate and seed,
and `CelestialSky` evaluates the Sun, Moon and sidereal directions for the
supplied time and site. The game supplies map IDs, persistence, time zone,
weather weights and durations, snapshots, and notifications.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
