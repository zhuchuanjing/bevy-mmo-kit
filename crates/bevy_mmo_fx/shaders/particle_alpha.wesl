import bevy_pbr::{
    decal::clustered::apply_decals,
    render::{
        forward_io::{FragmentOutput, VertexOutput},
        pbr_fragment::pbr_input_from_standard_material,
        pbr_functions::main_pass_post_lighting_processing,
    },
};

@if(MATERIAL_OIT_ENABLED)
import bevy_core_pipeline::oit::draw::oit_draw;

@fragment
fn fragment(mesh: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var input = pbr_input_from_standard_material(mesh, is_front);
    // 原版在纹理和顶点透明度相乘之后裁切，保留其余像素的半透明混合。
    if input.material.base_color.a <= 0.01 {
        discard;
    }
    apply_decals(&input);
    let color = main_pass_post_lighting_processing(input, input.material.base_color);
    @if(MATERIAL_OIT_ENABLED) {
        oit_draw(mesh.position, vec4(color.rgb * color.a, color.a));
        discard;
    }
    @else {
        return FragmentOutput(color);
    }
}
