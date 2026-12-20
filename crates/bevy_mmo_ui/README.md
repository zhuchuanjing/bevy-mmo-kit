# bevy_mmo_ui

Atlas slicing, tinting, XML layout interpretation, skins and browser text input.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `ui`、`ui_xml`、`ui_image`、`ui_skin`、`text_input`、`map_pick`.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_ui = "0.2"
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

## 0.2

Browser bindings use `globalThis.bevy_mmo`. Install the JavaScript bridge before initializing Wasm.
