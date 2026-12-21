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
bevy_mmo_render = "0.3.4"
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

## Adaptive effects

Install `post::PostPlugin`, use `post::prepare` for the main camera and sun,
and schedule `post::sync` after updating `post::Quality`. Schedule
`post::focus` after camera movement where depth of field is supported.
The controller uses real frame intervals and leaves the requested settings intact.
Make the sun passed to `prepare` the sole volumetric light for the managed view.

Two consecutive 0.75 s windows below 30 FPS reduce effects by one step.
Eight windows with sufficient headroom restore one step. The controller respects
a lower frame limit and delays repeated restoration attempts after a slowdown.
It keeps the output resolution, texture bias, far plane and grass unchanged.
The first step suspends light shafts, depth of field and motion blur, and uses
the low SSAO sample count. Later steps suspend bloom and cap shadow maps at
1024 and 512 pixels. Browser builds start with volumetric fog, depth of field,
motion blur and SSAO disabled and skip the first adaptive step. The native
camera retains its volumetric fog settings so that Bevy can retire the render
pass when the light is switched off.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
