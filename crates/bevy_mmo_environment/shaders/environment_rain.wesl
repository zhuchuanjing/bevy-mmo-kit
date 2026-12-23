import bevy_pbr::render::forward_io::Vertex;
import bevy_pbr::render::mesh_view_bindings::view;

import bevy_mmo_environment::shaders::ground_weather::sheltered;

struct Rain { volume: vec4<f32>, motion: vec4<f32>, roof_grid: vec4<f32> }
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var roof: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> rain: Rain;

struct Drop {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) opacity: f32,
    @location(2) flake: f32,
}
@vertex
fn vertex(v: Vertex) -> Drop {
    let time = rain.motion.x;
    let rain_amount = rain.volume.w;
    let snow_amount = rain.motion.z;
    let layer = floor(v.position.y);
    // 雨势增强时加密镜头附近的雨丝，保留原有远层和飘雪的覆盖范围。
    let side = select(select(28., 15., layer > 0.), 10., layer > 1.);
    let box_size = vec3<f32>(side, 21., side);
    let grain = fract(v.position.y);
    let weight = select(select(1., smoothstep(0.49, 0.77, rain_amount), layer > 0.), smoothstep(0.77, 1., rain_amount), layer > 1.);
    let flake = layer < 1. && fract(v.position.z * 719.) * (rain_amount + snow_amount) < snow_amount;
    let intensity = select(rain_amount * weight, snow_amount, flake);
    if intensity <= 0. {
        return Drop(vec4<f32>(2., 2., 2., 1.), v.uv, 0., 0.);
    }
    let speed = select(vec3<f32>(2.25 + 1.75 * layer, -15.5 - 3.0 * layer, 1.25),
        vec3<f32>(box_size.x / 56., -box_size.y / 14., box_size.z / 84.), flake);
    let drift = select(vec3<f32>(0.), vec3<f32>(
        0.54 * sin(time * 1.6 + v.position.x * 36.), 0.,
        0.45 * cos(time * 1.2 + v.position.z * 51.)), flake);
    let cell = fract(v.position + (speed * time + drift - rain.volume.xyz) / box_size + 0.5);
    let offset = (cell - 0.5) * box_size;
    let point = rain.volume.xyz + offset;
    if sheltered(roof, rain.roof_grid, point) {
        return Drop(vec4<f32>(2., 2., 2., 1.), v.uv, 0., 0.);
    }
    let direction = normalize(speed);
    let billboard = normalize(cross(direction, view.world_position.xyz - point) + vec3<f32>(0.00001));
    let size = mix(0.028, 0.125, grain);
    let snow_corner = point + vec3<f32>(0., 1., 0.) * ((v.uv.y - 0.5) * size)
        + billboard * ((v.uv.x - 0.5) * size);
    let rain_corner = point + direction * (v.uv.y * mix(0.13, 0.32, grain))
        + billboard * ((v.uv.x - 0.5) * mix(0.006, 0.016, grain));
    let corner = select(rain_corner, snow_corner, flake);
    var out: Drop;
    out.position = view.clip_from_world * vec4<f32>(corner, 1.);
    out.uv = v.uv;
    let edge = vec3<f32>(1.) - smoothstep(vec3<f32>(0.4), vec3<f32>(0.5), abs(cell - 0.5));
    let camera_distance = distance(point, view.world_position.xyz);
    let close_fade = select(smoothstep(0.75, 2.6, camera_distance), smoothstep(0.4, 2.0, camera_distance), flake);
    let fade = edge.x * edge.y * edge.z * close_fade;
    let density = min(rain_amount + snow_amount, 1.);
    out.opacity = select(0., fade * sqrt(intensity), fract(v.position.x * 489.) < density);
    out.flake = select(0., 1., flake);
    return out;
}
@fragment
fn fragment(in: Drop) -> @location(0) vec4<f32> {
    let streak = (1. - abs(in.uv.x * 2. - 1.)) * sin(in.uv.y * 3.141593);
    let flake = 1. - smoothstep(0.13, 0.47, distance(in.uv, vec2<f32>(0.5)));
    let tint = mix(vec3<f32>(0.45, 0.56, 0.72), vec3<f32>(0.85, 0.91, 1.), in.flake);
    return vec4<f32>(tint * (0.29 + 0.71 * rain.motion.y), mix(streak * 0.54, flake * 0.96, in.flake) * in.opacity);
}
