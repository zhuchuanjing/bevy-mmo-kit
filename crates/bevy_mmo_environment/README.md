# bevy_mmo_environment

World clocks, seasonal weather, Sun, Moon and star positions, sky, precipitation, fog and ground weather for Bevy 0.20.

Add `shaders::ShaderPlugin` after Bevy's default plugins. Accept the current map and instance in `environment::State`, apply authoritative snapshots, and use `State::sample` to drive the sky, precipitation, lighting, fog and ground materials. `sky_fog` also supports authored skyboxes and fog for fixed scenes.

`shaders::SnowMask` provides a tileable linear data texture for patches and
grains. The terrain and scene shaders combine it with slope, surface texture and
foliage coverage so roofs, branches, grass and ground accumulate snow differently.

The crate archive includes C# source files under `managed/` for authoritative .NET services. `WorldClock` samples a supplied anchor and rate. `CelestialSky` evaluates the Sun, Moon and star reference directions for a time and location. `WeatherPlan` samples seasonal precipitation and its effect on the ground from the supplied climate and seed. The game supplies climate, map and scene data, player messages, persistence, and time zone.

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
