import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{view_transmission_texture,view_transmission_sampler}
};
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var image: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var repeat_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var coverage: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var bump: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> st: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> bump_st: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var<uniform> adjustment: vec4<f32>;

fn original_uv(uv:vec2<f32>, transform:vec4<f32>) -> vec2<f32> {
    let coords = uv * transform.xy + transform.zw;
    return vec2<f32>(coords.x, 1. - coords.y);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    // XY/Glass/Space Distort 的 D3D9 路径。原偏移乘屏幕纹素尺寸，再做投影除法。
    let uv = original_uv(mesh.uv, st);
    let texel = textureSample(image, repeat_sampler, uv).rgb;
    let opacity = textureSample(coverage, repeat_sampler, uv).r * mesh.color.a * adjustment.w;
    let normal = textureSample(bump, repeat_sampler, original_uv(mesh.uv, bump_st)).rg * 2. - vec2<f32>(1.);
    let delta = normal * vec2<f32>(1., -1.) * (adjustment.z * opacity * mesh.position.w);
    let screen = (mesh.position.xy + delta) / vec2<f32>(textureDimensions(view_transmission_texture));
    let background = textureSampleLevel(view_transmission_texture, view_transmission_sampler, screen, 0.).rgb;
    let source = pow(max(texel, vec3<f32>(0.)), vec3<f32>(1./2.2));
    let tint = (source * adjustment.x + (source - vec3<f32>(.5)) * adjustment.y) * mesh.color.rgb;
    let result = pow(max(background, vec3<f32>(0.)), vec3<f32>(1./2.2)) + tint * opacity;
    return vec4<f32>(pow(max(result, vec3<f32>(0.)), vec3<f32>(2.2)), 1.);
}
