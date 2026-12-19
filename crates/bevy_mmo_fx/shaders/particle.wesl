import bevy_pbr::render::forward_io::VertexOutput;
import bevy_render::color_operations::{linear_to_srgb, srgb_to_linear};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var base: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var linear_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var coverage: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> params: vec4<f32>;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    // 原版 GlowEffectA_Alpha 在色彩纹理的伽马空间执行 _Add 和 _Filter。
    let rgb = linear_to_srgb(textureSample(base, linear_sampler, mesh.uv).rgb);
    let opacity = textureSample(coverage, linear_sampler, mesh.uv).r;
    let filtered = rgb * params.x + (rgb - vec3<f32>(0.5)) * params.y;
    return vec4<f32>(srgb_to_linear(saturate(filtered)), opacity);
}
