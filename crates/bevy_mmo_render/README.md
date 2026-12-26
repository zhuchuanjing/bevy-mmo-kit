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
bevy_mmo_render = "0.4.3"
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

For an application with its own camera effects, install only `post::AdaptivePlugin`.
Mark the active view with `view::MainCamera` and add `post::AdaptiveShadows`
to the scene sun if it supports dynamic shadows. Use `EffectLevel` for reflection
size and enablement. The full post plugin already installs the controller.

Two consecutive 0.75 s windows below 30 FPS or with frequent late frames reduce
effects by one step. Severe stalls shorten the window. A stable 30 Hz display
can try a higher setting after 32 windows.
Eight windows with sufficient headroom restore one step. The controller respects
a lower frame limit and delays repeated restoration attempts after a slowdown.
The last two steps limit the far plane, anti-aliasing and auto exposure.
The output resolution and texture bias remain unchanged.
The first step suspends light shafts, depth of field and motion blur, and uses
the low SSAO sample count. Later steps suspend bloom and cap shadow maps at
1024 and 512 pixels. Browser builds start with volumetric fog, depth of field,
motion blur and SSAO disabled and skip the first adaptive step. The native
camera retains its volumetric fog settings so that Bevy can retire the render
pass when the light is switched off.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
