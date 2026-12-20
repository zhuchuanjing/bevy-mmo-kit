# cpal 0.18.2 浏览器音频补丁

来源：crates.io 的 `cpal 0.18.2`。只保留 `Cargo.toml`、`build.rs`、`src/`、`README.md` 与 `LICENSE`，上游其余文件（`Cargo.lock`、`examples`、`Dockerfile`、CI 配置）未入库。

## 补丁内容

只改 `src/platform/mod.rs` 中 wasm 平台（`target_arch = "wasm32"`、`target_os = "unknown"`、`feature = "wasm-bindgen"`）的 `default_host()`：

- 上游写死返回 WebAudio 主机，AudioWorklet 主机即使随 `feature = "audioworklet"` 与 `target_feature = "atomics"` 编译进来也永远不会被 `cpal::default_host()` 选中；根工程通过 `compat/crates/rodio` 将 Bevy 0.20.1 的音频依赖接到 rodio 0.23。rodio 0.23 只调用 `cpal::default_host()`，bevy_audio 只调用 `DeviceSinkBuilder::open_default_sink()`，因此仅启用特性没有任何效果。
- 现在先检查 AudioWorklet 主机的 `HostTrait::is_available()`（要求 `window.AudioWorklet` 存在且 `window.crossOriginIsolated` 为真）；可用时再调用 `AudioWorkletHost::new()`，成功则返回 AudioWorklet 主机。
- AudioWorklet 未启用、未开启 `+atomics`、页面未跨源隔离或 `new()` 失败时，回退到原有的 WebAudio 主机，保持原行为。
- 上游其余代码保持原样。补丁处用中文注释标明。

## 构建前提

- 补丁只有在 wasm 目标同时启用 `cpal` 的 `audioworklet` 特性和 `target_feature = "atomics"` 时才会编译进 AudioWorklet 分支。使用方在 Wasm 依赖中启用 `audioworklet`；构建脚本需用 nightly 加 `-Zbuild-std=std,panic_abort`（依赖 `rust-src`），并设置 `RUSTFLAGS="-C target-feature=+atomics,+bulk-memory,+mutable-globals"`。原生构建不能带这份 `RUSTFLAGS`。
- 浏览器页面需要 `Cross-Origin-Opener-Policy: same-origin` 与 `Cross-Origin-Embedder-Policy: require-corp` 才能让 `window.crossOriginIsolated` 为真并启用 SharedArrayBuffer。
