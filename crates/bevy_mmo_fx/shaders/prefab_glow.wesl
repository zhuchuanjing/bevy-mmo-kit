import bevy_pbr::render::forward_io::VertexOutput;
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var image: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var image_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var coverage: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> tint: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> adjustment: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> st: vec4<f32>;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    // 原动作的偏移在 Unity 纹理空间定义，应用 ST 后才翻转纵坐标。
    let original = mesh.uv * st.xy + st.zw;
    let uv = vec2<f32>(original.x, 1. - original.y);
    let source = pow(max(textureSample(image, image_sampler, uv).rgb, vec3<f32>(0.)), vec3<f32>(1./2.2));
    let adjusted = source * adjustment.x + (source - vec3<f32>(0.5)) * adjustment.y;
@if(VERTEX_COLORS)
    let rgba = tint * mesh.color;
@else
    let rgba = tint;
    let rgb = pow(clamp(adjusted * rgba.rgb, vec3<f32>(0.), vec3<f32>(1.)), vec3<f32>(2.2));
    let mask = textureSample(coverage, image_sampler, uv).r;
    // 源色滤色层只取贴图遮罩，柔和粒子层还要乘顶点和材质透明度。
    let opacity = select(mask * rgba.a, mask, adjustment.z < -1.5);
    if adjustment.z > 0. { return vec4<f32>(rgb, opacity); }
    // Bevy Add 的预乘输出，对应原件 SrcAlpha One。
    return vec4<f32>(rgb * opacity, 0.);
}
