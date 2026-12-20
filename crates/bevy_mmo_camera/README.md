# bevy_mmo_camera

Orbit camera input conversion, turn smoothing, occlusion probes and view markers.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `camera`、`camera_probe`、`view`.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_camera = "0.1.1"
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
