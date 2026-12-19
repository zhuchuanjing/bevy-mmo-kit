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
    let p = position.xz;
    let drainage = noise(p * 0.41) * 0.68 + noise(p * 1.77) * 0.32;
    let puddle = smoothstep(0.61, 0.94, up) * smoothstep(0.57, 0.80, weather.x - 0.35 * drainage);
    let hold = smoothstep(0.45, 0.95, up) * (0.66 + 0.34 * drainage);
    let snow = smoothstep(0.22, 0.62, weather.y + hold * 0.37 - 0.16 * stone) * weather.y * hold;
    let film = saturate(puddle + weather.x * (0.14 + 0.21 * stone)) * (1. - snow);
    let wet = color * mix(vec3<f32>(1.), mix(vec3<f32>(0.56, 0.62, 0.67), vec3<f32>(0.75, 0.79, 0.81), stone), weather.x * (1. - snow));
    let micro = mix(0.55, 0.88, noise(p * 5.1));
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
