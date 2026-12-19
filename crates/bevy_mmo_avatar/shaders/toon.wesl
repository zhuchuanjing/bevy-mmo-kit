@if(DISTANCE_FOG) import bevy_pbr::render::pbr_functions::apply_fog;
import bevy_pbr::render::{forward_io::VertexOutput,mesh_view_bindings::{view,lights},shadows::fetch_directional_shadow};
@if(DISTANCE_FOG) import bevy_pbr::render::{mesh_view_bindings::fog};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var diffuse: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var tile_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var ramp: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var ramp_sampler: sampler;
struct ToonUniforms {
    params: vec4<f32>,
    tint: vec4<f32>,
    ambient: vec4<f32>,
    light_color: vec4<f32>,
    direction: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> material: ToonUniforms;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var coverage: texture_2d<f32>;

@fragment
fn fragment(mesh:VertexOutput)->@location(0) vec4<f32>{
    let base=textureSampleBias(diffuse,tile_sampler,mesh.uv,view.mip_bias);
    let alpha=textureSampleBias(coverage,tile_sampler,mesh.uv,view.mip_bias).r*material.tint.a;
    let t=dot(mesh.world_normal,material.direction.xyz)*0.5+0.5;
    // 源着色器查 (t,t)。RGBA 数据导出时已逐级倒置行序，采样时还原 V。
    let shade=textureSample(ramp,ramp_sampler,vec2<f32>(t,1.-t)).rgb;
    if alpha<=material.params.x {discard;}
    var shadow=1.;
    if lights.n_directional_lights>0u {
        let depth=(view.view_from_world*mesh.world_position).z;
        shadow=fetch_directional_shadow(0u,mesh.world_position,normalize(mesh.world_normal),depth,mesh.position.xy);
    }
    let color=vec4<f32>(base.rgb*material.tint.rgb*(material.ambient.rgb+2.*material.light_color.rgb*shade*shadow),alpha);
@if(DISTANCE_FOG) return apply_fog(fog,color,mesh.world_position.xyz,view.world_position.xyz,mesh.position.xy);
@else return color;
}
