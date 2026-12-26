@if(DISTANCE_FOG) import bevy_pbr::render::{mesh_view_bindings::fog,pbr_functions::apply_fog};
import bevy_pbr::render::{forward_io::{Vertex,decompress_vertex},mesh_functions,mesh_view_bindings::view,view_transformations::position_world_to_clip};
@if(SKINNED) import bevy_pbr::render::skinning;
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var mask: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var mask_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> edge_color: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> parameters: vec4<f32>;

struct Edge {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world: vec3<f32>,
}

@vertex
fn vertex(input:Vertex)->Edge {
    let v=decompress_vertex(input,input.instance_index);
@if(SKINNED) {
    let model=skinning::skin_model(v.joint_indices,v.joint_weights,input.instance_index);
    let normal=skinning::skin_normals(model,v.normal);
}
@else {
    let model=mesh_functions::get_world_from_local(input.instance_index);
    let normal=mesh_functions::mesh_normal_local_to_world(v.normal,input.instance_index);
}
    let world=mesh_functions::mesh_position_local_to_world(model,vec4<f32>(v.position,1.));
    let clip=position_world_to_clip(world.xyz);
    let n=(view.view_from_world*vec4<f32>(normal,0.)).xy;
    let delta=n*vec2<f32>(view.clip_from_view[0][0],view.clip_from_view[1][1])*parameters.x;
    return Edge(vec4<f32>(clip.xy+delta,clip.zw),v.uv,world.xyz);
}

@fragment
fn fragment(edge:Edge)->@location(0) vec4<f32>{
    let color=edge_color*textureSampleBias(mask,mask_sampler,edge.uv,view.mip_bias).r;
    if color.a<=0.01 {discard;}
    @if(DISTANCE_FOG) return apply_fog(fog,color,edge.world,view.world_position.xyz,edge.position.xy);
    @else return color;
}
