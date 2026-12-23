import bevy_pbr::render::forward_io::Vertex;
import bevy_pbr::render::mesh_view_bindings::view;

struct Sky {
    sun: vec4<f32>,
    moon: vec4<f32>,
    pole: vec4<f32>,
    meridian: vec4<f32>,
    cloud_time: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> sky: Sky;

struct SkyVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) direction: vec3<f32>,
}

@vertex
fn vertex(v: Vertex) -> SkyVertex {
    var out: SkyVertex;
    let clip = view.clip_from_world * vec4<f32>(v.position, 0.);
    out.position = vec4<f32>(clip.xy, clip.w * 0.000001, clip.w);
    out.direction = v.position;
    return out;
}

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(vec3<f32>(p.xyx) * 0.1031);
    let v = q + dot(q, q.yzx + 33.33);
    return fract((v.x + v.y) * v.z);
}

fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = smoothstep(vec2<f32>(0.), vec2<f32>(1.), fract(p));
    return mix(mix(hash(cell), hash(cell + vec2<f32>(1., 0.)), f.x),
        mix(hash(cell + vec2<f32>(0., 1.)), hash(cell + 1.), f.x), f.y);
}

// 星带固定在天球中。沿银河经纬投影，星云的明亮核心、尘埃裂谷和细碎星团分开采样。
fn star_layer(uv: vec2<f32>, count: f32, cutoff: f32) -> vec3<f32> {
    let field = fract(uv + 1.) * vec2<f32>(count, count * 0.5);
    let cell = floor(field);
    let power = hash(cell + 91.);
    // 星核和光晕都在阈值下归零，先省去空星格的后三次散列。
    if power <= min(cutoff, 0.9988) { return vec3<f32>(0.); }
    let offset = vec2<f32>(hash(cell + 7.), hash(cell + 23.)) * 0.7 + 0.15;
    let delta = fract(field) - offset;
    let r = length(delta);
    let size = mix(0.068, 0.148, smoothstep(0.988, 1., power));
    let core = 1. - smoothstep(0., size, r);
    let halo = (1. - smoothstep(0., 0.36, r)) * 0.075;
    let tint = mix(vec3<f32>(0.42, 0.65, 1.), vec3<f32>(1., 0.77, 0.51), hash(cell + 71.));
    let glare = smoothstep(0.9988, 1., power) * exp(-7. * r);
    return tint * ((core + halo) * smoothstep(cutoff, 1., power) + 1.4 * glare);
}

fn milky_way(dir: vec3<f32>) -> vec3<f32> {
    let core = normalize(vec3<f32>(0.16, -0.18, 0.97));
    let axis = normalize(cross(core, vec3<f32>(0.94, -0.28, -0.14)));
    let h = dot(dir, axis);
    let s = dot(dir, core);
    let latitude = asin(clamp(h, -1., 1.));
    if abs(latitude) >= 0.68 || s <= -1. { return vec3<f32>(0.); }
    let longitude = atan2(dot(dir, cross(axis, core)), s);
    let uv = vec2<f32>(longitude, latitude);
    let p = uv * vec2<f32>(3.4, 8.);
    let curl = noise(p + 18.4) - 0.5;
    let q = p + vec2<f32>(noise(p * 1.5), curl) * 0.63;
    let gas = 0.34 * noise(q * 2.) + 0.27 * noise(q * 4.3 + 7.) +
        0.18 * noise(q * 9.7) + 0.1 * noise(q * 21.) + 0.07 * noise(q * 49.) + 0.04 * noise(q * 113.);
    let lane = latitude + 0.105 * curl + 0.08 * (gas - 0.5);
    let ridge = exp(-abs(lane) * 10.);
    let nucleus = exp(-longitude * longitude * 4. - lane * lane * 31.);
    let dust = smoothstep(0.012, 0.105, abs(lane - 0.014) + 0.075 * (gas - 0.45));
    let band = smoothstep(0.26, 0.77, gas) * (0.06 + 0.94 * dust);
    let haze = vec3<f32>(0.022, 0.043, 0.13) * exp(-lane * lane * 17.);
    let nebula = mix(vec3<f32>(0.063, 0.148, 0.53), vec3<f32>(0.51, 0.093, 0.29), smoothstep(0.37, 0.73, noise(q)));
    let glow = nebula * (0.22 + ridge) + vec3<f32>(0.94, 0.59, 0.255) * nucleus;
    let stars = star_layer(uv / vec2<f32>(6.283185, 3.141593), 1336., 0.67);
    return (haze + band * glow + stars * (0.27 + ridge + nucleus)) *
        (1. - smoothstep(0.24, 0.68, abs(latitude))) * smoothstep(-1., -0.85, s);
}

@fragment
fn fragment(in: SkyVertex) -> @location(0) vec4<f32> {
    let d = normalize(in.direction);
    let day = sky.sun.w;
    let horizon = 1. - smoothstep(0., 0.68, abs(d.y));
    let sun_angle = dot(d, sky.sun.xyz);
    let twilight = (1. - smoothstep(0.02, 0.28, abs(sky.sun.y))) * horizon;
    let blue = mix(vec3<f32>(0.025, 0.088, 0.25), vec3<f32>(0.43, 0.58, 0.72), horizon);
    let night = mix(vec3<f32>(0.002, 0.004, 0.014), vec3<f32>(0.008, 0.014, 0.033), horizon);
    var color = mix(night, blue, day);
    color += vec3<f32>(0.42, 0.13, 0.033) * twilight * (0.18 + 0.82 * pow(max(0., sun_angle), 5.));
    let sky_visible = smoothstep(-0.025, 0.035, d.y);
    color += (smoothstep(0.99991, 0.999965, sun_angle) * 20. + pow(max(0., sun_angle), 90.) * 0.12)
        * vec3<f32>(1., 0.68 + 0.29 * day, 0.39 + 0.53 * day) * sky_visible;

    if day < 1. && d.y > 0. {
        let east = normalize(cross(sky.pole.xyz, sky.meridian.xyz));
        let dir = vec3<f32>(dot(d, sky.meridian.xyz), dot(d, east), dot(d, sky.pole.xyz));
        // 双投影在各自极区前淡出，星点不会在天极拉成长条。
        var stars = vec3<f32>(0.);
        if abs(dir.x) < 0.88 {
            let equatorial = vec2<f32>(atan2(dir.y, dir.z) / 6.283185, asin(dir.x) / 3.141593);
            stars = 3.2 * star_layer(equatorial, 464., 0.955) * (1. - smoothstep(0.55, 0.88, abs(dir.x)));
        }
        if abs(dir.y) < 0.88 {
            let polar = vec2<f32>(atan2(dir.z, dir.x) / 6.283185, asin(dir.y) / 3.141593);
            stars += 1.45 * star_layer(polar, 850., 0.908) * (1. - smoothstep(0.55, 0.88, abs(dir.y)));
        }
        let sky_depth = smoothstep(0., 0.34, d.y) * (1. - day) * (1. - 0.86 * sky.pole.w);
        color += (stars + milky_way(dir)) * sky_depth;
    }

    // 放大月盘的视角，真实方位和明暗分界仍取自日月方向。新月时月晕随亮面收起。
    let lunar = dot(d, sky.moon.xyz);
    let full = 0.5 - 0.5 * cos(sky.moon.w * 6.283185);
    let radius = 0.052;
    let r2 = max(0., 2. * (1. - lunar)) / (radius * radius);
    let halo = (0.17 * exp(-0.036 * r2) + 0.85 * exp(-0.77 * r2)) * full;
    color += vec3<f32>(0.42, 0.64, 1.) * (1. - day) * sky_visible * halo;
    if r2 < 1.045 {
        let disk = 1. - smoothstep(0.955, 1.045, r2);
        let surface = (d - lunar * sky.moon.xyz) / radius;
        let depth = sqrt(max(0., 1. - dot(surface, surface)));
        let normal = surface - depth * sky.moon.xyz;
        let lit = smoothstep(-0.026, 0.075, dot(normal, sky.sun.xyz));
        // 月海、明亮高地和细碎纹理随月面运动，不随相机转动。
        let right = normalize(cross(sky.pole.xyz, sky.moon.xyz));
        let uv = vec2<f32>(dot(surface, right), dot(surface, cross(sky.moon.xyz, right)));
        let relief = 0.52 * noise(uv * 3.1 + 9.) + 0.26 * noise(uv * 7.2) +
            0.15 * noise(uv * 17.5) + 0.07 * noise(uv * 42.);
        let maria = smoothstep(0.32, 0.63, relief);
        let light = (0.69 + 0.31 * depth) * (0.65 + 1.65 * maria + 0.62 * relief);
        let face = vec3<f32>(0.019, 0.032, 0.063) + vec3<f32>(0.95, 0.96, 1.) * lit * light;
        color = mix(color, face, disk * sky_visible * (1. - day * (1. - lit * 0.32)));
    }

    let overcast = mix(vec3<f32>(0.018, 0.025, 0.043), vec3<f32>(0.39, 0.45, 0.51), day);
    let haze = clamp(sky.meridian.w * (0.33 + 0.63 * horizon), 0., 1.);
    if sky_visible == 0. { return vec4<f32>(mix(color, overcast, haze), 1.); }
    let cloud_xy = d.xz / max(0.18, d.y + 0.24) * 2.8;
    let theta = sky.cloud_time.x * 6.283185;
    let p = cloud_xy + vec2<f32>(sin(theta), cos(theta)) * 0.7;
    let density = 0.66 * noise(p) + 0.24 * noise(p * 2.1) + 0.10 * noise(p * 4.5);
    let cloud = smoothstep(0.91 - 0.75 * sky.pole.w, 1.06 - 0.62 * sky.pole.w, density) * sky_visible;
    let silver = smoothstep(0.12, 0.53, cloud) * (1. - smoothstep(0.57, 0.94, cloud));
    let rim = vec3<f32>(0.46, 0.6, 1.) * (1. - day) * max(lunar,0.) * full * 0.23 +
        vec3<f32>(1., 0.69, 0.40) * max(sun_angle,0.) * day * (0.15 + 0.55 * twilight);
    let storm = max(sky.cloud_time.y, sky.cloud_time.z * 0.46);
    color = mix(color, overcast * (1.35 - density * (0.65 + 0.42 * storm)), cloud) + silver * rim;
    color = mix(color, overcast, haze);
    return vec4<f32>(color, 1.);
}
