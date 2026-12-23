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

// 每次撞击都重选落点。中心短促飞溅，波峰和随后两圈衰减的波纹向外传播。
// 局部坐标留出传播半径，涟漪不会被格子的边界截断。
fn strike(p: vec2<f32>, clock: f32, rate: f32) -> vec4<f32> {
    let cell = floor(p);
    let time = clock * rate + hash(cell);
    let burst = cell + vec2<f32>(floor(time) * 0.73, 19.);
    let age = fract(time);
    let center = 0.32 + 0.36 * vec2<f32>(hash(burst), hash(burst.yx + 3.7));
    let v = fract(p) - center;
    let r = length(v);
    let front = 0.30 * sqrt(age);
    let radial = r - front;
    let life = (1. - smoothstep(0.12, 1., age)) * (1. - smoothstep(0.28, 0.32, r));
    let crest = life * (1. - smoothstep(0.008, 0.041, abs(radial)));
    let wake = life * (1. - smoothstep(0.019, 0.14, abs(radial + 0.034)));
    let slope = sin(radial * 92.) * (0.22 * crest + 0.12 * wake);
    let splash = (1. - smoothstep(0.01, 0.09, r)) * (1. - smoothstep(0., 0.19, age));
    return vec4<f32>(v / max(0.025, r) * slope, crest, splash);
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
    let rain = weather.z;
    let storm = smoothstep(0.74, 1., rain);
    let downpour = smoothstep(0.38, 0.85, rain);
    // 雨刚落下时石板先有水光。平缓处按湿度积水，坡面只保留流动水膜。
    let moisture = max(weather.x, rain * (0.38 + 0.17 * stone));
    let pool = moisture + 0.13 * downpour + 0.07 * stone - 0.53 * drainage;
    let puddle = smoothstep(0.946, 0.998, up) * smoothstep(0.36, 0.78, pool);
    let hold = smoothstep(0.42, 0.96, up);
    let resistance = 0.12 + 0.72 * drainage + 0.09 * stone;
    let snow_depth = (1.50 * weather.y + 0.12 * snow_map.y) * hold;
    let snow = smoothstep(resistance - 0.055, resistance + 0.065, snow_depth) * smoothstep(0.015, 0.09, weather.y);
    let film = saturate(puddle + moisture * (0.14 + 0.21 * stone)) * (1. - snow);
    var wet = color * mix(vec3<f32>(1.), mix(vec3<f32>(0.56, 0.62, 0.67), vec3<f32>(0.75, 0.79, 0.81), stone), moisture * (1. - snow));
    let grain = mix(0.88, 1., mix(0.5, snow_map.x, 1. - smoothstep(7., 24., distance)));
    let snow_color = vec3<f32>(0.91, 0.94, 0.97) * grain;
    var detail = normalize(mix(normal, vec3<f32>(0., 1., 0.), puddle * 0.6 + snow * 0.24));
    if rain > 0. && distance < 24. && snow < 1. {
        let fade = (1. - smoothstep(8., 24., distance)) * (1. - snow);
        let open_water = mix(0.15, 1., puddle);
        let first = strike(p * 2.3, clock, 1.48);
        var drops = first * rain;
        if downpour > 0. {
            let crossed = vec2<f32>(p.x * 0.8 - p.y * 0.6, p.x * 0.6 + p.y * 0.8);
            let second = strike(crossed * 3.8, clock, 2.28);
            let slope = vec2<f32>(dot(second.xy, vec2<f32>(0.8, 0.6)), dot(second.xy, vec2<f32>(-0.6, 0.8)));
            drops += vec4<f32>(slope, second.zw) * downpour;
        }
        if storm > 0. && distance < 12. {
            drops += strike(p * 6.4, clock, 3.1) * storm * (1. - smoothstep(5., 12., distance));
        }
        let flow = downpour * (1. - smoothstep(0.951, 0.997, up)) * smoothstep(0.25, 0.80, up);
        var runoff = vec2<f32>(0.);
        if flow > 0. {
            // 等高线向低处移动，局部凹槽会聚水，坡面不画一整片静止水洼。
            let stream = noise(p * 3.7) * 0.67 + 0.33 * drainage;
            let wave = sin(position.y * 36. + clock * 8. + stream * 15.);
            runoff = normal.xz * (wave * flow * smoothstep(0.37, 0.72, stream) * 0.48);
            wet *= 1. - 0.19 * stream * flow * fade;
        }
        let slope = (drops.xy * open_water + runoff) * fade;
        detail = normalize(detail + vec3<f32>(slope.x, 0., slope.y));
        let glint = (0.115 * drops.z * open_water + 0.56 * drops.w) * fade;
        wet += vec3<f32>(0.67, 0.83, 1.) * glint;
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
    let roof = smoothstep(0.18, 0.67, normal_y);
    let branch = smoothstep(-0.03, 0.75, normal_y) * texture_support;
    let grip = select(select(roof, branch, canopy), texture_support * 0.57, grass);
    let ridge = 0.16 + 0.64 * drift + 0.12 * snow_map.y;
    let snow = smoothstep(ridge - 0.045, ridge + 0.065, snow_amount * grip * 1.90)
        * smoothstep(0.01, 0.10, snow_amount);
    let pale = select(vec3<f32>(0.89, 0.93, 0.97), vec3<f32>(0.77, 0.83, 0.89), canopy);
    let frost = pale * mix(0.83, 1., snow_map.x);
    return vec4<f32>(mix(color, frost, snow), snow);
}

// 屋顶遮挡按世界格心读取，不能对两个高度字节做线性过滤。
fn sheltered(roof: texture_2d<f32>, grid: vec4<f32>, point: vec3<f32>) -> bool {
    if grid.z == 0. { return false; }
    let p = (point.xz-grid.xy)*grid.zw;
    if any(p<vec2<f32>(0.)) || any(p>=vec2<f32>(textureDimensions(roof,0))) { return false; }
    let pair = textureLoad(roof,vec2<i32>(p),0).rg;
    let height = dot(pair,vec2<f32>(255.,65280.));
    return height>0. && (height-32768.)/32. > point.y+0.5;
}

// 从天光色温连续过渡到室内暖光，保留材质、烘焙明暗和法线起伏。
fn room_light(sky: vec3<f32>, up: f32) -> vec3<f32> {
    let night = 1.-smoothstep(0.51,0.97,sky.r/max(sky.b,0.001));
    return night*vec3<f32>(0.56,0.385,0.23)*(0.82+0.18*up);
}
