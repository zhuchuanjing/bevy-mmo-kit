import bevy_pbr::render::forward_io::Vertex;
import bevy_pbr::render::mesh_view_bindings::view;

struct Rain { volume: vec4<f32>, motion: vec4<f32> }
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> rain: Rain;

struct Drop {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) opacity: f32,
}
@vertex
fn vertex(v: Vertex) -> Drop {
    let box_size = vec3<f32>(28., 21., 28.);
    let time = rain.motion.x;
    let speed = vec3<f32>(2.25, -17.5, 0.75);
    let cell = fract(v.position + (speed * time - rain.volume.xyz) / box_size + 0.5);
    let offset = (cell - 0.5) * box_size;
    let point = rain.volume.xyz + offset;
    let direction = normalize(speed);
    let billboard = normalize(cross(direction, view.world_position.xyz - point) + vec3<f32>(0.00001));
    let corner = point + direction * (v.uv.y * 0.54) + billboard * ((v.uv.x - 0.5) * 0.025);
    var out: Drop;
    out.position = view.clip_from_world * vec4<f32>(corner, 1.);
    out.uv = v.uv;
    let edge = vec3<f32>(1.) - smoothstep(vec3<f32>(0.4), vec3<f32>(0.5), abs(cell - 0.5));
    let fade = (edge.x * edge.y * edge.z) * smoothstep(0.4, 2.0, distance(point, view.world_position.xyz));
    out.opacity = select(0., fade * sqrt(rain.volume.w), fract(v.position.x * 489.) < rain.volume.w);
    return out;
}
@fragment
fn fragment(in: Drop) -> @location(0) vec4<f32> {
    let streak = (1. - abs(in.uv.x * 2. - 1.)) * sin(in.uv.y * 3.141593);
    return vec4<f32>(vec3<f32>(0.45, 0.56, 0.72) * rain.motion.y, streak * in.opacity * 0.57);
}
