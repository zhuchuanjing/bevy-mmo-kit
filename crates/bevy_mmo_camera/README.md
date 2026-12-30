# bevy_mmo_camera

Orbit camera input conversion, turn smoothing, occlusion probes and view markers.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `camera`、`camera_probe`、`view`.

Use `camera::portrait` with normalized progress to orbit the subject, move in for a close-up and return to the original view. Pass its temporary orbit and target height to the regular collision-aware camera.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_camera = "0.1.3"
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.

For touch input, call `camera::OrbitTouches::begin_frame`, pass the window's touch events to `track` in order, then call `finish_frame`. Allow only contacts starting on the scene. A joystick or UI finger can remain held while two other fingers control distance. Apply `zoom` once per frame. Use `ZoomSmoothing::distance` before camera obstruction tests and preserve the target orbit between frames.
