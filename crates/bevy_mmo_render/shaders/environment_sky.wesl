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

    let east = normalize(cross(sky.pole.xyz, sky.meridian.xyz));
    let equatorial = vec2<f32>(atan2(dot(d, east), dot(d, sky.meridian.xyz)) / 6.283185,
        asin(clamp(dot(d, sky.pole.xyz), -1., 1.)) / 3.141593);
    let field = fract(equatorial + 1.) * vec2<f32>(576., 288.);
    let cell = floor(field);
    let amber = hash(cell + 91.);
    let offset = vec2<f32>(hash(cell + 7.), hash(cell + 23.)) * 0.66 + 0.17;
    let spot = 1. - smoothstep(0.025, 0.13, length(fract(field) - offset));
    color += spot * select(0., pow(amber, 6.) * 1.6, amber > 0.986) * (1. - day) * sky_visible;

    let lunar = dot(d, sky.moon.xyz);
    let radius = 0.012;
    let disk = smoothstep(0.999920, 0.999937, lunar);
    if disk > 0. {
        let surface = (d - lunar * sky.moon.xyz) / radius;
        let normal = surface - sqrt(max(0., 1. - dot(surface, surface))) * sky.moon.xyz;
        let lit = smoothstep(-0.025, 0.08, dot(normal, sky.sun.xyz));
        color = mix(color, vec3<f32>(0.56, 0.63, 0.74) * (0.035 + lit * 2.0), disk * sky_visible);
    }

    let cloud_xy = d.xz / max(0.18, d.y + 0.24) * 2.8;
    let theta = sky.cloud_time.x * 6.283185;
    let p = cloud_xy + vec2<f32>(sin(theta), cos(theta)) * 0.7;
    let density = 0.66 * noise(p) + 0.24 * noise(p * 2.1) + 0.10 * noise(p * 4.5);
    let cloud = smoothstep(0.91 - 0.75 * sky.pole.w, 1.06 - 0.62 * sky.pole.w, density) * sky_visible;
    let overcast = mix(vec3<f32>(0.018, 0.025, 0.043), vec3<f32>(0.39, 0.45, 0.51), day);
    color = mix(color, overcast, cloud);
    color = mix(color, overcast, clamp(sky.meridian.w * (0.33 + 0.63 * horizon), 0., 1.));
    return vec4<f32>(color, 1.);
}
