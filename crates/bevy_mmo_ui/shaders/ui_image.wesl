import bevy_ui_render::ui_vertex_output::UiVertexOutput;

@group(1) @binding(0) var color_map: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;
@group(1) @binding(2) var coverage_map: texture_2d<f32>;
@group(1) @binding(3) var<uniform> bounds: vec4<f32>;

// 已加载的旧网页仅绑定 0 至 3。新材质在编译管线时声明颜色参数。
@if(UI_IMAGE_TINT)
@group(1) @binding(4) var<uniform> tint: vec4<f32>;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    // 将双线性过滤限制在切片的首末像素中心，避免邻片和压缩块补边渗入。
    let p = clamp(mix(bounds.xy, bounds.zw, in.uv), bounds.xy + 0.5, bounds.zw - 0.5);
    let rgb = textureSample(color_map, linear_sampler, p / vec2<f32>(textureDimensions(color_map))).rgb;
    let a = textureSample(coverage_map, linear_sampler, p / vec2<f32>(textureDimensions(coverage_map))).r;
    var result = vec4<f32>(rgb, a);
    @if(UI_IMAGE_TINT) {
        result *= tint;
    }
    return result;
}
