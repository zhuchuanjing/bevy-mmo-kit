# bevy_mmo_kit

Integrated Bevy 0.20 runtime. Add `EngineShaders` after the asset plugin. Use separate `webgpu-web` and `webgl-web` builds.

## Integration

- Load the asset plugin before `EngineShaders`. The component crates remain usable individually.
- For WebGL2, pass `--config <kit>/web/webgl.toml --profile web` to Cargo. The optional profile overrides optimize Bevy, wgpu and engine packages for speed. Keep application-specific overrides in a separate Cargo config. Measure frame times and compressed download size together. WebGPU builds keep the host profile.
- Serve the files in `web/` together as ES modules. Pass `wasmBase`, `textureDirs`, `mapNames`, `sceneStages` and an application-specific `storageKey` to `createPage`. Supply authentication and custom hooks in `extra`. The page exposes `globalThis.bevy_mmo` before Wasm starts. The query parameter `v` versions scripts and `a` versions the asset manifest and Wasm.
- Locate this package and its resolved `bevy_mmo_terrain` and `bevy_mmo_environment` dependencies with `cargo metadata`. Use the terrain package’s `src/grid.rs` as module `grid`, import `grid::Grid`, include `navigation/ffi.rs`, and invoke `export_navigation!(move_step, clip_npc_ray);` in a Rust 2024 cdylib.
- Compile the C# sources under `managed/` with .NET 11 and Google.Protobuf. Provide the matching `Library`, `MoveSymbol` and `RaySymbol` string constants in a partial `Navigation` class. Call `GameSocket.ListenAt(port, handler, allowedOrigins, cookieName)` on loopback. Pass a Unix socket path to `Redis`. Each record key owns its session, removal and save metadata. Games provide record bytes and account policy.
- The Python tools support legacy prefab and clip import, grass placement, Wasm packaging and HTTP compression. Scene import requires UnityPy and NumPy. Brotli packaging uses the brotli module.

- Deserialize scene batches and terrain scales with `manifest::Map` and vegetation with `manifest::Grass`. Call `Grass::validate` with the byte length of the instance buffer before creating meshes.
- Use `detectBackend` with a separate script directory per graphics backend. `audioSupport` reports missing worklet features and PCM sharing eligibility. Pass its `shared` field to `audioBridge`. Both transports run with ordinary Wasm memory.
- `tools.texture.write_ktx` and `tools.bc.write_ktx` accept `array=True` for a single-layer array. One layer still defaults to a regular 2D texture. `tools.ktx2.read_ktx2` returns the exact KTX2 `layer_count` and the number of payload layers in `layers`. Use `tools.ktx2.layer_count(path)` to inspect just the header.
- `tools.transcode` preserves the array binding and encodes raw ASTC and layered KTX2 assets to BC7. It needs astc-encoder-py, NumPy, Pillow, etcpak and texture2ddecoder.

## Checks

Run `cargo test --workspace` from the repository root. From this package, run `python3 -B -m unittest tools.test_audio tools.test_audio_scene tools.test_wasm_http`. With Chrome and Playwright installed, run `node web/audio.test.cjs`, `node web/text_input.test.cjs`, then `dotnet build tests/Transport.csproj -c Release` and `node tests/transport.cjs`. For the navigation checks, put `navigation/*.rs` and the terrain crate’s `src/grid.rs` together in a temporary directory and run `rustc --edition 2024 --test test.rs -o check && ./check`.

## Offline pipeline

The tools package also reads UnityWeb scene graphs and skeletal meshes, converts binary scenery batches, samples terrain, rasterizes navigation masks, handles KTX2 mip chains, and packages Wasm. Use `tools.blocking.RASTER` to locate the standalone Rust rasterizer. Supply map-specific surface classification and height conventions in the application. Texture tests require Pillow, NumPy, astc-encoder-py, texture2ddecoder and etcpak. Run `python3 -B -m unittest discover -s tools -t .` to check the Python tools.

For record storage tests, run `dotnet run --project tests/Records.csproj -- /path/to/temporary/redis.sock` with an isolated Redis instance. The application supplies the roster size and recovery period. It maps the internal creation and delivery results to its own protocol.

### Combined gate collisions

The managed navigation grid and Bevy terrain reader accept the same optional
`switch` and `combined` fields documented in
[the terrain crate](https://docs.rs/crate/bevy_mmo_terrain/0.1.6).
Send the switch index and its value through the normal gate change method.
The server keeps animation time and collision selection local to each room.
Run `dotnet run --project tests/NavigationGrid.csproj` to check the grid
during playback, after a pause and in a second room.

### Outdoor scenes

Use `trail::itinerary` with game-supplied destinations and the current ground grid.
It returns player navigation nodes in travel order or the first unreachable objective.
`joint_position` transforms the sampled saddle joint through the skeleton and
`tour_eye` probes alternate viewing angles when the camera is squeezed against a wall.
Feed `ambience::Outdoor` an environment frame, the scene volume and a normalized stride phase.
It handles wind, rain, thunder, snow, birds, insects, footsteps and hoofbeats.
Regional music stays with `audio_scene::SceneAudio`.

## Distance-based detail

Add `lod::LodPlugin` once to the app with a single perspective `MainCamera` and a
`SceneSun`. The village demo enables it by default. For a native A/B run, start
the same executable with `BEVY_MMO_LOD=0` to disable the plugin.

The plugin prepares two reduced meshes from each eligible landscape or skinned
mesh as it enters the scene. The renderer uploads alternate meshes for objects
marked visible by a camera or shadow pass. A newly visible object keeps its
existing mesh for one frame. Uploaded meshes remain available for later
transitions. Terrain preserves every tile edge. Grass uses stable groups of
stems. Building, canopy and skinned meshes reuse the original vertex attributes.
Picking and navigation keep the source data. The main view and reflections share
one visual mesh. Directional shadows can select a different mesh on reserved layer 31
while the scene sun has shadow maps enabled. Each band has 8% hysteresis.

Animation systems can call `LodView::sample` with virtual time, the world position
and a stable actor ID before writing bone poses. Update root motion, events and
action clocks every frame. Use one sampling decision for a rider and mount.
Keep the followed character at full animation rate.

### Desktop input and rendering

On Linux, call `desktop::linux_pools(plugins)` before installing default plugins to
limit compute workers on large hosts. With schedutil and unrestricted scheduling,
this requests a minimum utilization of 1024 for the launch thread. Schedule
`desktop::complete_mouse_motion` after Bevy input and before camera controls to
handle desktops that report only cursor positions. On Linux and Windows, insert
`desktop::NvidiaInstances { automatic: true }` immediately after RenderPlugin.
On NVIDIA Vulkan this prepares instances on the CPU and waits for outstanding
pipeline creation at exit. Set automatic to false for explicit benchmark modes.
Use `desktop::cpu_preprocessing` for manual CPU preparation.

### Browser resources

Pass a boolean `graphicsMobile` to `createPage` to receive `highGraphics` in
the manifest selector. Set `useFirstVertex` to request the WebGL2 first vertex
convention when the renderer acquires its context. Standalone hosts can use
`prepareWebGL2(canvas)` before initialization.

Build content-addressed bundles with `tools.batches.web_batches`. Pass a stage
predicate and a grouping function that separates texture variants and returns
`None` for files that must stay independent. Pass the same stage predicate as
`batchStage` in the browser. Supply matching `textureDirs` for variant selection.
Use `retainAsset(key)` for files that should be loaded once on demand and
`immutableAsset(object)` only for versioned or content-addressed objects.
Run `node --test web/resources.test.cjs web/page.test.cjs` and
`python3 -B -m unittest tools.test_batches`.

### Streaming static scenery

Use `tools.scenery_pages.build(batches, data)` to derive an MSP1 core and a dictionary of content-addressed files. Keep original exports for editing. Supply the core as `Props.bytes` with partitioning enabled. The static mesh callback receives positions and triangles immediately for camera and roof queries. Gates, water and blended meshes retain their original data. Custom hosts can use `scenery::pages::Reader` and `LandscapeChunk::instance` with the same core.

Install `LodPlugin` and insert `scenery::pages::PageLoader` with a function that takes a filename and returns a Bevy I/O task. Serve the files separately. The plugin checks length and SHA-256, retries failures twice, and reports outstanding batches and errors through `Streaming`. Use the default world layer and identity parents. Only allow translated instances with shaders that apply the mesh transform.
