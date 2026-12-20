# Bevy 0.20.1 text input patches

These two packages backport Bevy's [editable text value change](https://github.com/bevyengine/bevy/pull/25532) and [password masking](https://github.com/bevyengine/bevy/pull/25117) to the Bevy 0.20.1 packages. Both patches are upstream code. The stable copy retains its existing placeholder support level.

Consumers using masked fields patch both packages from this repository. The widget patch prevents clipboard copies and accessibility values from exposing the password. The text patch keeps the editor layout masked while preserving cursor movement, editing and IME composition.

The `bevy_mmo_*` packages remain registry dependencies. These two packages are Git patches for Bevy consumers and are excluded from this workspace's crates.io releases.

## Browser audio

The `cpal` 0.18.2 patch and the `rodio` 0.22.2 compatibility package are also Git dependencies. Patch both in the application manifest. The rodio package re-exports rodio 0.23. See [AudioWorklet build requirements](crates/cpal/PATCH.md). The vendored CPAL sources retain their upstream Apache 2.0 license. Only the Wasm default host selection differs from upstream.
