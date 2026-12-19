# bevy_mmo_net

Binary websocket frames, in-flight requests, browser entry bridge and platform sign-in.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `wire`、`exchange`、`web_page`、`native`、`platform`、`site`、`roster`.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_net = "0.1.0"
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
