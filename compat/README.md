# Bevy 0.20.1 text input patches

These two packages backport Bevy's [editable text value change](https://github.com/bevyengine/bevy/pull/25532) and [password masking](https://github.com/bevyengine/bevy/pull/25117) to the Bevy 0.20.1 packages. Both patches are upstream code. The stable copy retains its existing placeholder support level.

Consumers using masked fields patch both packages from this repository. The widget patch prevents clipboard copies and accessibility values from exposing the password. The text patch keeps the editor layout masked while preserving cursor movement, editing and IME composition.

The `bevy_mmo_*` packages remain registry dependencies. These two packages are Git patches for Bevy consumers and are excluded from this workspace's crates.io releases.

## Browser audio

The `cpal` 0.18.2 patch and the `rodio` 0.22.2 compatibility package are also Git dependencies. Patch both in the application manifest. The rodio package re-exports rodio 0.23. See [AudioWorklet build requirements](crates/cpal/PATCH.md). The vendored CPAL sources retain their upstream Apache 2.0 license. Only the Wasm default host selection differs from upstream.

## WebGPU buffer initialization

The [wgpu 30.0.2 patch](patches/wgpu-30.0.2-webgpu-queue-buffer-init.patch) uses a queue upload to initialize GPU-only buffers on browser WebGPU. This avoids the synchronous GPU-process call made by WebKit's `getMappedRange`. The patch keeps the reported buffer size and zero-filled alignment padding.

Applications using Bevy 0.20.1 can pin `compat/crates/wgpu`, `compat/crates/bevy_render`, and `compat/crates/bevy_pbr` together from this repository. Browser WebGPU initializes buffers through queue uploads and compiles pipelines asynchronously. Input and asset loading keep running while the renderer waits to acquire the next drawable. Lighting statistics and shader buffer readbacks wait for pending pipeline compilation and recycle their buffers if the browser rejects a mapping. See [WebKit bug 324043](https://bugs.webkit.org/show_bug.cgi?id=324043).

## WebGL2 mesh bindings

The Bevy 0.20.1 `bevy_pbr` patch reuses model and skin bind groups on the CPU preprocessing path when the device has no shader storage buffers. Reuse requires the same instance buffer range, layouts and mesh metadata buffer. The cache tracks both orders of the current and previous skin buffers and releases entries when their slabs disappear. Lightmaps and morph targets are still prepared each frame.

## WebGL2 binding replay

The [wgpu-hal 30.0.2 patch](patches/wgpu-hal-30.0.2-webgl-replay.patch) skips identical WebGL2 texture views, samplers, uniform ranges and vertex attribute declarations before they leave Wasm. Pin `wgpu-hal` alongside `wgpu` at the same Git revision. Native GLES and browser WebGPU retain their upstream execution paths. The vendored sources keep the upstream MIT and Apache 2.0 licenses.

A fresh cache lives inside each locked command buffer replay. Binding a different mip range invalidates the same texture on other units. A skipped binding can change a generic buffer or active texture selection. Replay restores those side effects before operations outside the draw-state allowlist and before returning control. Framebuffer resets, copies, clears, barriers and dispatches discard tracked state. No draw, upload or synchronization is skipped.

The WebGL2 queue keeps the selected array buffer separate from the pointers captured by its vertex array. It updates the enable bit, divisor and pointer independently for each location. The pointer key includes the buffer, stride, full byte offset including the emulated first instance, binding index, component count, format and integer conversion mode. A pipeline switch can reuse a location before the next draw. Unused locations are disabled before drawing or leaving the tracked sequence. No cached state survives a command buffer, so external writes, buffer deletion and replacement of the vertex array between submissions cannot reuse stale bindings.

WebGL2 encodes long command lists in 256-command pages. When the queue returns completed command buffers, each encoder recycles up to 1.5 MiB of empty pages from the latest submission. Smaller passes can release unused pages. The pipeline and its draws also share one reference-counted first-instance uniform location.

Run `cargo test --manifest-path compat/crates/wgpu-hal/Cargo.toml --features gles --lib webgl_replay` for the state tests and check a Wasm consumer with its WebGL2 backend enabled. The patch applies to the unpacked registry package with `git apply`.

## Metal binding replay

The [Metal patch for wgpu-hal 30.0.2](patches/wgpu-hal-30.0.2-metal-bindings.patch) tracks texture views and samplers by absolute Metal slot and shader stage. It skips a setter only while the same Metal object remains in that slot on that encoder. Overlapping layouts replace the tracked object. Every render or compute pass starts with empty slots. Discarding an encoding also clears them. The patch keeps all resource declarations, dynamic buffer updates, draws and debug validation.

Run `cargo test --manifest-path compat/crates/wgpu-hal/Cargo.toml --features metal --lib metal_bindings` on macOS. The Metal and WebGL2 patches apply independently.
