# Bevy 0.20.1 text input patches

These two packages backport Bevy's [editable text value change](https://github.com/bevyengine/bevy/pull/25532) and [password masking](https://github.com/bevyengine/bevy/pull/25117) to the Bevy 0.20.1 packages. Both patches are upstream code. The stable copy retains its existing placeholder support level.

Consumers using masked fields patch both packages from this repository. The widget patch prevents clipboard copies and accessibility values from exposing the password. The text patch keeps the editor layout masked while preserving cursor movement, editing and IME composition.

The `bevy_mmo_*` packages remain registry dependencies. These two packages are Git patches for Bevy consumers and are excluded from this workspace's crates.io releases.
