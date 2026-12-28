# bevy_mmo_avatar

Skeleton binding, pose blending, toon ramps, and in-window model previews.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `skin`、`motion`、`toon`、`role_preview`、`role_sphere`、`locomotion`、`gait`、`peer_motion`、`pose`.

Use `peer_motion::PeerMotion` to play position updates and jumps on one timeline.
`gait::Gait` synchronizes forward and backward strides across riding animations.
`pose` blends interrupted actions from the displayed pose, shares identical samples
within a frame, and limits rotational lag along bone chains.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_avatar = "0.2.2-rc.4"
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

Custom outline shaders should read width from the first component of
the vec4 uniform at binding 3. The Rust `Outline::width` field remains a float.
The vertex and fragment stages both receive `OUTLINE_ALIGNED_WIDTH`.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
