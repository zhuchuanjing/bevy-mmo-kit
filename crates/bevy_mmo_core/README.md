# bevy_mmo_core

ASTC / BC7 texture loading, mip generation, and keyframe curve sampling.

Part of the `bevy-mmo-kit` workspace: the reusable Bevy extensions extracted from the
client engine of *Jiang Hun Three Kingdoms* (将魂三国), a long-running 3D MMORPG.

## What is inside

Modules include `texture`, `original_astc`, `curve` and `runtime_table`.

### Runtime data tables

Use the matching kit's `tools/runtime_table.py` at build time to turn each UTF-8
source table into a self-contained RDT1 file. Call
`bevy_mmo_core::runtime_table::decode::<T>(&bytes)` with a Serde target type.
Owned fields outlive the input. Borrowed strings point into the input buffer.

Each file starts with the four bytes `RDT1`, a little-endian u32 body length
and a little-endian CRC32 of the body. The body holds a string pool, ordered
field layouts and one tagged root value. Tables share no global state. The
reader checks bounds and limits nesting to 96 levels. The CRC detects accidental
corruption. Content hashes and version binding belong to the asset pipeline.

The encoder preserves signed 64-bit and unsigned 64-bit integers and finite
binary64 values. It uses narrower encodings only for exactly representable
values. Duplicate source keys and non-finite numbers are rejected. Keep the
source files in the editing pipeline and ship the resulting binary bytes.

The crate keeps the engine side of the pipeline and leaves every game-specific rule
to the caller: resource locations, action tables, appearance lists, and gameplay
numbers all stay outside.

## Install

```toml
[dependencies]
bevy_mmo_core = "0.1.0"
```

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
