import bevy_pbr::render::forward_io::Vertex;
import bevy_pbr::render::mesh_view_bindings::view;

struct Rain { volume: vec4<f32>, motion: vec4<f32> }
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> rain: Rain;

struct Drop {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) opacity: f32,
    @location(2) flake: f32,
}
@vertex
fn vertex(v: Vertex) -> Drop {
    let box_size = vec3<f32>(28., 21., 28.);
    let time = rain.motion.x;
    let rain_amount = rain.volume.w;
    let snow_amount = rain.motion.z;
    let flake = fract(v.position.z * 719.) * (rain_amount + snow_amount) < snow_amount;
    let intensity = select(rain_amount, snow_amount, flake);
    let speed = select(vec3<f32>(2.25, -17.5, 0.75),
        vec3<f32>(box_size.x / 56., -box_size.y / 14., box_size.z / 84.), flake);
    let drift = select(vec3<f32>(0.), vec3<f32>(
        0.38 * sin(time * 1.6 + v.position.x * 36.), 0.,
        0.30 * cos(time * 1.2 + v.position.z * 51.)), flake);
    let cell = fract(v.position + (speed * time + drift - rain.volume.xyz) / box_size + 0.5);
    let offset = (cell - 0.5) * box_size;
    let point = rain.volume.xyz + offset;
    let direction = normalize(speed);
    let billboard = normalize(cross(direction, view.world_position.xyz - point) + vec3<f32>(0.00001));
    let size = mix(0.025, 0.083, v.position.y);
    let snow_corner = point + vec3<f32>(0., 1., 0.) * ((v.uv.y - 0.5) * size)
        + billboard * ((v.uv.x - 0.5) * size);
    let rain_corner = point + direction * (v.uv.y * 0.54) + billboard * ((v.uv.x - 0.5) * 0.025);
    let corner = select(rain_corner, snow_corner, flake);
    var out: Drop;
    out.position = view.clip_from_world * vec4<f32>(corner, 1.);
    out.uv = v.uv;
    let edge = vec3<f32>(1.) - smoothstep(vec3<f32>(0.4), vec3<f32>(0.5), abs(cell - 0.5));
    let fade = (edge.x * edge.y * edge.z) * smoothstep(0.4, 2.0, distance(point, view.world_position.xyz));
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
    return vec4<f32>(tint * rain.motion.y, mix(streak * 0.57, flake * 0.83, in.flake) * in.opacity);
}
