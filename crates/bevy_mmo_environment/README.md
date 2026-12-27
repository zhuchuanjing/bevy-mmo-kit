# bevy_mmo_environment

World clocks, seasonal weather, Sun, Moon and star positions, sky, precipitation, fog and ground weather for Bevy 0.20.

Add `shaders::ShaderPlugin` after Bevy's default plugins. Accept the current map and instance in `environment::State`, apply authoritative snapshots, and use `State::sample` to drive the sky, precipitation, lighting, fog and ground materials. `sky_fog` also supports authored skyboxes and fog for fixed scenes.

`shaders::SnowMask` provides a tileable linear data texture for patches and
grains. The terrain and scene shaders combine it with slope, surface texture and
foliage coverage so roofs, branches, grass and ground accumulate snow differently.

The embedded night sky places a procedural Milky Way, dust lanes and star fields in the rotating celestial frame. The stylized moon keeps the supplied direction and phase, with a wider disc, mottled highlands and a phase-dependent halo. Cloud cover and fog attenuate the emission. Rain and snow change the cloud shading. Ground materials use the same frame for wet stone, puddles, expanding impact rings and runoff on slopes. Stronger rainfall adds streaks and overlapping impacts. Wetness outlasts the rain according to the ground state supplied by the host.

The crate archive includes C# source files under `managed/` for authoritative .NET services. `WorldClock` samples a supplied anchor and rate. `CelestialSky` evaluates the Sun, Moon and star reference directions for a time and location. `WeatherPlan` samples seasonal precipitation and its effect on the ground from the supplied climate and seed. The game supplies climate, map and scene data, player messages, persistence, and time zone.

Use `roof::RoofBuilder` with the scene bounds in world XZ coordinates and a cell size in meters. Add the world-space triangles of static roofs before batching or LOD. Insert the result of `finish` as a `roof::WeatherRoof` resource on each scene change. An empty builder clears the previous roof. Precipitation and `WeatherRoof::sheltered` use the same height and slope tolerance.

Use `world_environment::precipitation(&mut meshes, material, drops_per_layer, layers)` for a custom rain or snow material. Each indexed quad has a random position seed and four UV corners. The integer part of Y selects the layer. The shader expands the quad around the camera. The built-in `rain_mesh` uses three layers of 768 drops.

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
