# How snow settles in a Bevy world

![Snow falls over Wolong Village. White drifts break up the stone road, with bare paving and snow on the branches above.](images/weather/wolong-snow.png)

*Wolong Village in Jiang Hun Three Kingdoms Classic, captured in a native Bevy 0.20 client connected to the game server.*

The first pass made the village look as if someone had turned down the saturation. We were using the amount of accumulated snow as a blend factor across the whole surface. The ground turned gray, and the branches and roofs barely changed. The effect started to read as snow when we used the same value to decide **where snow could settle**. Some patches now go nearly white while the neighboring stones keep their color and texture.

| Clear weather | Snowfall and settled snow |
| :---: | :---: |
| ![Clear-weather capture of the same stone road and trees](images/weather/wolong-clear.png) | ![The same camera position during snowfall, with patches of exposed stone between drifts](images/weather/wolong-snow.png) |

These are two in-game captures from the same fixed camera on separate winter mornings.

## The flakes and the ground follow different clocks

The server picks a weather pattern from the map seed, the current time slot, and the season’s weights. It sends the current and upcoming weather with the game clock and samples for the Sun, Moon, and star field. The game supplies the climate, location, and network messages. [`bevy_mmo_environment`](../crates/bevy_mmo_environment) supplies the simulation and client-side interpolation.

Snowfall is an intensity that can change quickly. Settled snow and wetness are separate values. The authoritative model recomputes them from a bounded history of weather slots, so a player joining late sees the same accumulation as a player who watched the storm arrive. Snow builds up, melts faster in rain, and contributes to wetness as it melts. The client interpolates the ground values over the full weather slot. When the last flakes disappear, the snow can still be on the road.

In a server test in Wolong Village, one dry slot after a storm took normalized snow cover from 0.456 toward 0.392. Two players in the same instance received the same values. Entering a fixed-environment scene cleared the dynamic weather. Returning to the village picked up its current snow again.

## One weather state, different surfaces

The shaders share a tileable 128 × 128 two-channel linear texture. One channel varies the fine snow grain and the other varies how snow clusters. The materials also use their own surface information.

- **Stone and earth.** World-space noise, slope, and the existing stone weights set the accumulation threshold. Crossing that threshold produces pale patches with soft edges. As snow deepens, those patches grow into one another and the stretches of exposed paving get smaller.
- **Trees and grass.** Upward-facing branches and stronger parts of the foliage mask catch more snow. Grass catches a lighter dusting toward the tips. The original alpha still defines each leaf and blade, so the gaps in the canopy stay open.
- **Buildings.** Roofs, ledges, and steps catch snow according to their upward slope. Near-vertical walls and the sides of wooden crates keep their original materials.

![Close-up of snow on branches, an eave, and the tops of wooden crates in Wolong Village](images/weather/wolong-snow-roof.png)

*The close-up shows how the same accumulation value lands differently on the tree, the eave, and the crates.*

Rain uses the wetness side of the same model. It darkens the surface, changes its roughness, and adds a water film and animated ripples in flatter areas. The film can linger after the rain ends.

## Follow the implementation

- [Authoritative seasonal weather and surface accumulation](../crates/bevy_mmo_environment/managed/MapWeather.cs)
- [Environment snapshots and client interpolation](../crates/bevy_mmo_environment/src/environment.rs)
- [WESL for ground, roof, and foliage snow](../crates/bevy_mmo_environment/shaders/ground_weather.wesl)
- [Snowfall and rain particles](../crates/bevy_mmo_environment/shaders/environment_rain.wesl)
- [Terrain and scene material integration](../crates/bevy_mmo_terrain)

The captures show the Mac native test build. The native clients and the project’s Wasm targets passed compilation checks. Visual testing across the browser and texture-format combinations is still pending.
