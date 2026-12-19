import bevy_pbr::prepass::io::VertexOutput;
@if(PREPASS_FRAGMENT)
import bevy_pbr::prepass::io::FragmentOutput;
@if(MOTION_VECTOR_PREPASS)
import bevy_pbr::prepass::bindings::previous_view_uniforms;
import bevy_pbr::render::mesh_view_bindings::view;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var diffuse: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var repeat_sampler: sampler;
struct ToonCutoutUniforms {
    params: vec4<f32>,
    tint: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> material: ToonCutoutUniforms;

@if(LEAF_COVERAGE || TOON_CUTOUT)
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var coverage: texture_2d<f32>;

// 影子、深度、法线和速度缓冲共用前向材质的透明裁切边界。
@if(PREPASS_FRAGMENT)
@fragment fn fragment(mesh:VertexOutput)->FragmentOutput {
@if(TOON_CUTOUT)
    if textureSampleBias(coverage,repeat_sampler,mesh.uv,view.mip_bias).r*material.tint.a<=material.params.x {discard;}
@elif(LEAF_COVERAGE)
    if textureSampleBias(coverage,repeat_sampler,mesh.uv,view.mip_bias).r<material.params.x {discard;}
@elif(MAY_DISCARD)
    if material.params.x>0. && textureSampleBias(diffuse,repeat_sampler,mesh.uv,view.mip_bias).a<material.params.x {discard;}
    var out:FragmentOutput;
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth=mesh.unclipped_depth;
@if(NORMAL_PREPASS)
    out.normal=vec4<f32>(normalize(mesh.world_normal)*0.5+vec3<f32>(0.5),1.);
@if(MOTION_VECTOR_PREPASS) {
    let now=view.unjittered_clip_from_world*mesh.world_position;
    let prev=previous_view_uniforms.unjittered_clip_from_world*mesh.previous_world_position;
    out.motion_vector=(now.xy/now.w-prev.xy/prev.w)*vec2<f32>(0.5,-0.5);
}
    return out;
}
@else
@fragment fn fragment(mesh:VertexOutput){
@if(TOON_CUTOUT)
    if textureSampleBias(coverage,repeat_sampler,mesh.uv,view.mip_bias).r*material.tint.a<=material.params.x {discard;}
@elif(LEAF_COVERAGE)
    if textureSampleBias(coverage,repeat_sampler,mesh.uv,view.mip_bias).r<material.params.x {discard;}
@elif(MAY_DISCARD)
    if material.params.x>0. && textureSampleBias(diffuse,repeat_sampler,mesh.uv,view.mip_bias).a<material.params.x {discard;}
}
