# bevy_mmo_audio

UnityWeb audio extraction, playback layers and scene music state machine.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules: `audio`、`audio_play`、`audio_scene`.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_audio = "0.1.0"
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
