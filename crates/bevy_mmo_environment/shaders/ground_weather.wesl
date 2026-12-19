struct GroundSurface {
    color: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    film: f32,
}

fn hash(cell: vec2<f32>) -> f32 {
    let p = fract(cell * vec2<f32>(0.1031, 0.1030));
    let mixed = p + dot(p, p.yx + 19.19);
    return fract(mixed.x * mixed.y * 17.17);
}

fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = smoothstep(vec2<f32>(0.), vec2<f32>(1.), fract(p));
    return mix(
        mix(hash(cell), hash(cell + vec2<f32>(1., 0.)), f.x),
        mix(hash(cell + vec2<f32>(0., 1.)), hash(cell + vec2<f32>(1.)), f.x), f.y);
}

fn ground_surface(
    color: vec3<f32>, normal: vec3<f32>, roughness: f32, position: vec3<f32>,
    up: f32, stone: f32, distance: f32, weather: vec3<f32>, clock: f32,
) -> GroundSurface {
    return ground_surface_with_mask(color, normal, roughness, position, up, stone, distance,
        weather, clock, vec2<f32>(0.5, 0.));
}

fn ground_surface_with_mask(
    color: vec3<f32>, normal: vec3<f32>, roughness: f32, position: vec3<f32>,
    up: f32, stone: f32, distance: f32, weather: vec3<f32>, clock: f32, snow_map: vec2<f32>,
) -> GroundSurface {
    let p = position.xz;
    let drainage = noise(p * 0.41) * 0.68 + noise(p * 1.77) * 0.32;
    let puddle = smoothstep(0.61, 0.94, up) * smoothstep(0.57, 0.80, weather.x - 0.35 * drainage);
    let hold = smoothstep(0.45, 0.95, up) * (0.66 + 0.34 * drainage);
    let snow = smoothstep(0.20, 0.62, weather.y + hold * 0.37 - 0.16 * stone + snow_map.y * 0.14) * weather.y * hold;
    let film = saturate(puddle + weather.x * (0.14 + 0.21 * stone)) * (1. - snow);
    let wet = color * mix(vec3<f32>(1.), mix(vec3<f32>(0.56, 0.62, 0.67), vec3<f32>(0.75, 0.79, 0.81), stone), weather.x * (1. - snow));
    let micro = mix(0.62, 0.91, mix(0.5, snow_map.x, 1. - smoothstep(7., 24., distance)));
    let snow_color = vec3<f32>(0.77, 0.84, 0.90) * micro * (0.92 + 0.08 * drainage);
    var detail = normalize(mix(normal, vec3<f32>(0., 1., 0.), puddle * 0.6));
    if weather.z > 0. && puddle > 0. && distance < 18. {
        let cell = floor(p * 2.5);
        let seed = hash(cell);
        let offset = vec2<f32>(seed, hash(cell + vec2<f32>(3., 7.))) * 0.3 + 0.35;
        let delta = fract(p * 2.5) - offset;
        let radius = length(delta);
        let age = fract(clock * (1.15 + seed * 0.6) + seed);
        let ring = (1. - smoothstep(0.01, 0.085, abs(radius - age * 0.37))) * (1. - age);
        let amplitude = ring * puddle * weather.z * (1. - smoothstep(6., 18., distance));
        let ripple = delta / max(0.04, radius) * sin((radius - age * 0.37) * 62.) * amplitude * 0.32;
        detail = normalize(detail + vec3<f32>(ripple.x, 0., ripple.y));
    }
    return GroundSurface(
        mix(wet, snow_color, snow),
        detail,
        mix(mix(roughness, 0.18, film), 0.84, snow),
        film,
    );
}

fn scenery_snow(
    color: vec3<f32>, position: vec3<f32>, normal_y: f32, texture_support: f32,
    snow_amount: f32, snow_map: vec2<f32>, canopy: bool, grass: bool,
) -> vec4<f32> {
    let drift = noise(position.xz * 0.71 + position.y * 0.19);
    let slope = smoothstep(0.16, 0.72, normal_y);
    let shell = select(slope, smoothstep(-0.15, 0.84, normal_y) * 0.65, canopy);
    let grip = select(shell, texture_support * 0.44, grass);
    let support = mix(0.68, 1., texture_support);
    let crust = smoothstep(0.2, 0.72, snow_amount + drift * 0.31 + snow_map.y * 0.17);
    let snow = saturate(snow_amount * grip * support * crust * select(1.55, 1.2, canopy || grass));
    let grain = mix(0.68, 0.94, snow_map.x);
    let frost = vec3<f32>(0.81, 0.88, 0.96) * grain;
    return vec4<f32>(mix(color, frost, snow), snow);
}
