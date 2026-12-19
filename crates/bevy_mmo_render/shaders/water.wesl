@if(DISTANCE_FOG) import bevy_pbr::render::pbr_functions::apply_fog;
@if(DISTANCE_FOG) import bevy_pbr::render::mesh_view_bindings::fog;
// 深度预通道在 WebGL2 下不挂，这段导入与下面两处调用随之消失。
@if(DEPTH_PREPASS) import bevy_pbr::prepass::utils::prepass_depth;
import bevy_pbr::{
    render::{
        forward_io::{Vertex,VertexOutput,decompress_vertex},
        mesh_view_bindings::{view,globals,lights,view_transmission_texture,view_transmission_sampler},
        view_transformations::position_world_to_clip,
        shadows::fetch_directional_shadow
    }
};
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var main_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var repeat_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var ripple_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var foam_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var reflection_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var bed_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var clamp_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var<uniform> p: array<vec4<f32>,11>;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var<uniform> rings: array<vec4<f32>,6>;
@if(WATER_SCENE_LAYOUT)
@group(constants::MATERIAL_BIND_GROUP) @binding(9) var<uniform> bed_domain: vec4<f32>;

// 帧号计数用存储缓冲回读。WebGL2 没有存储缓冲，这两段绑定与计数函数都不存在。
@if(WATER_SAMPLES)
@group(constants::MATERIAL_BIND_GROUP) @binding(10) var<storage,read_write> samples: array<atomic<u32>>;
@if(WATER_SAMPLES)
@group(constants::MATERIAL_BIND_GROUP) @binding(11) var<uniform> slot: u32;

// 记录本帧是否画到这处水面。同一个槽位只写一次。
@if(WATER_SAMPLES)
fn mark_sample(index:u32, frame:u32) {
    if atomicLoad(&samples[index]) != frame {
        atomicMax(&samples[index],frame);
    }
}

// WaterShader.vertexOffsetObjectSpace 使用物体空间顶点相位及 _Time.w。
@vertex
fn vertex(input:Vertex)->VertexOutput {
    let v=decompress_vertex(input,input.instance_index);
    let phase=(v.color.x+3.*globals.time*p[7].z)*p[9].y;
    let wave=sin(phase)*p[9].x*1.5*v.color.y*p[10].z;
    let pos=v.position+v.normal*wave;
    var out:VertexOutput;
    out.world_position=vec4<f32>(pos,1.);
    out.position=position_world_to_clip(pos);
    out.world_normal=v.normal;
    out.world_tangent=v.tangent;
    out.uv=v.uv;
    out.uv_b=v.uv_b;
    out.color=vec4<f32>(v.position,1.);
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index=input.instance_index;
    return out;
}

// 角色脚步激起的环纹。只在脚步经过的水面计算，随时间向外传播并衰减。
fn wake(position:vec2<f32>)->vec2<f32>{
    var slope=vec2<f32>(0.);
    for(var i=0;i<6;i++){
        let ring=rings[i];
        let age=globals.time-ring.z;
        if ring.w>0. && age>=0. && age<1.68 {
            let diff=position-ring.xy;
            let radius=length(diff);
            let phase=radius-age*1.52;
            let envelope=(1.-smoothstep(0.,0.49,abs(phase)))*(1.-age/1.68);
            slope+=diff/max(radius,0.03)*sin(phase*21.)*envelope*ring.w*0.032;
        }
    }
    return slope;
}

// 从主相机的实际不透明场景采样。反向 Z 下折射点若落到岸边或人物前景，退回原像素。
fn transmitted(pixel:vec4<f32>,offset:vec2<f32>)->vec3<f32>{
    let size=vec2<f32>(textureDimensions(view_transmission_texture));
    let q=clamp(pixel.xy+offset,vec2<f32>(0.5),size-vec2<f32>(0.5));
@if(DEPTH_PREPASS)
    let uv=select(q,pixel.xy,prepass_depth(vec4<f32>(q,0.,0.),0u)>pixel.z)/size;
@else
    let uv=q/size;
    return textureSampleLevel(view_transmission_texture,view_transmission_sampler,uv,0.).rgb;
}

fn flip_uv(value:vec2<f32>)->vec2<f32>{
    return vec2<f32>(value.x,1.-value.y);
}

@if(BED_HEIGHT_FIELD)
fn terrain_sample(cell: vec2<i32>) -> f32 {
    let texel = textureLoad(bed_tex, cell, 0);
    // GLES 3.0 没有 packUnorm4x8，按河床高度图原有的小端字节顺序还原高度。
    @if(WEBGL2) {
        let bytes = vec4<u32>(texel * 255.0 + 0.5);
        let bits = bytes.x | (bytes.y << 8u) | (bytes.z << 16u) | (bytes.w << 24u);
        return bitcast<f32>(bits);
    }
    @else {
        return bitcast<f32>(pack4x8unorm(texel));
    }
}

@if(BED_HEIGHT_FIELD)
fn terrain_bed(pos: vec2<f32>) -> f32 {
    let hi=vec2<i32>(textureDimensions(bed_tex))-vec2<i32>(1);
    let q=clamp((pos-bed_domain.xy)*bed_domain.zw,vec2<f32>(0.),vec2<f32>(1.))*vec2<f32>(hi);
    let c=min(vec2<i32>(q),hi-vec2<i32>(1));
    let f=q-vec2<f32>(c);
    // 与地形网格共用从右下到左上的对角线。
    return terrain_sample(c)*max(0.,1.-f.x-f.y)
        +terrain_sample(c+vec2<i32>(1,0))*min(f.x,1.-f.y)
        +terrain_sample(c+vec2<i32>(0,1))*min(f.y,1.-f.x)
        +terrain_sample(c+vec2<i32>(1))*max(0.,f.x+f.y-1.);
}

@fragment
fn fragment(mesh:VertexOutput)->@location(0) vec4<f32>{
    let pos=mesh.world_position.xyz;
    let V=normalize(view.world_position.xyz-pos);
    let Z=(view.view_from_world*mesh.world_position).z;
    let sky_light=min(lights.ambient_color.rgb/80.,vec3<f32>(1.));
    // 关闭高级水面时，沿用 XYGlassWater 的基础颜色与抓屏扰动。
    if p[10].z<0.5 {
        let uv=flip_uv(mesh.uv*p[0].xy)+globals.time*p[1].zw;
        let bump=textureSample(ripple_tex,repeat_sampler,uv).rg*2.-vec2<f32>(1.);
        let water=textureSample(main_tex,repeat_sampler,uv);
        let color=mix(transmitted(mesh.position,bump*128.),water.rgb*vec3<f32>(0.7,1.,0.7)*sky_light,0.2*water.a);
        @if(DISTANCE_FOG) return apply_fog(fog,vec4<f32>(color,1.),mesh.world_position.xyz,view.world_position.xyz,mesh.position.xy);
        @else return vec4<f32>(color,1.);
    }
@if(DEPTH_PREPASS)
    let opaque=prepass_depth(mesh.position,0u);
@else
    // 没有深度预通道时按水面自身深度计，不做前景遮挡剔除。
    let opaque=mesh.position.z;
    // 反向深度。只停用被前景完全挡住的镜像相机，水面本身继续逐像素检测。
    let occluded=mesh.position.z+0.000001 < opaque;
    // 遮挡信号每 8×8 像素取一个即可。未取到时保留倒影，可见信号则必须覆盖所有像素。
    @if(WATER_SAMPLES)
    if occluded {
        if ((u32(mesh.position.x) | u32(mesh.position.y)) & 7u) == 0u {
            mark_sample(slot,globals.frame_count);
        }
    }
    @if(WATER_SAMPLES)
    if !occluded {
        mark_sample(slot+1u,globals.frame_count);
    }
    if occluded {
        discard;
    }
@if(WATER_SCENE_LAYOUT && !BED_HEIGHT_FIELD)
    let bed_extent=vec2<f32>(textureDimensions(bed_tex));
@if(WATER_SCENE_LAYOUT && !BED_HEIGHT_FIELD)
    let bed_uv=(clamp((pos.xz*vec2<f32>(1.,-1.)-bed_domain.xy)*bed_domain.zw,vec2<f32>(0.),vec2<f32>(1.))*(bed_extent-vec2<f32>(1.))+vec2<f32>(0.5))/bed_extent;
@if(!WATER_SCENE_LAYOUT)
    let bed_uv=(clamp(pos.xz*vec2<f32>(1.,-1.)/900.,vec2<f32>(0.),vec2<f32>(1.))*512.+vec2<f32>(0.5))/513.;
@if(BED_HEIGHT_FIELD)
    let depth=max(0.,pos.y-terrain_bed(pos.xz*vec2<f32>(1.,-1.)));
@else
    let depth=max(0.,pos.y-dot(textureSample(bed_tex,clamp_sampler,bed_uv).rg,vec2<f32>(652.8,2.55)));
@if(DEPTH_PREPASS)
    let thickness=max(0.,view.clip_from_view[3][2]/max(0.000001,opaque)+Z);
@else
    // 没有深度预通道时用河床深度估算视线厚度。
    let thickness=depth/max(0.24,abs(dot(mesh.world_normal,V)));
    let fade=saturate(p[8].xy*thickness);

    // XYWaterHelper 的每处水体独立速度、独立泡沫 UV 及法线贴图。
    let shift=globals.time*p[1].zw;
    let uv=flip_uv(mesh.uv*p[0].zw);
    let a=textureSample(ripple_tex,repeat_sampler,uv+shift).ag;
    let b=textureSample(ripple_tex,repeat_sampler,uv.yx*1.53+p[6].zw*globals.time*p[7].y*0.045).ga;
    let waves=(a-vec2<f32>(0.5))*2.+(b-vec2<f32>(0.5))*0.65;
    let T=normalize(mesh.world_tangent.xyz);
    let B=normalize(cross(mesh.world_normal,T))*mesh.world_tangent.w;
    let ring=wake(pos.xz);
    let perturb=T*waves.x+B*waves.y+vec3<f32>(ring.x,0.,ring.y);
    let N=normalize(mesh.world_normal+perturb);
    let projected=(view.view_from_world*vec4<f32>(perturb,0.)).xy*vec2<f32>(1.,-1.);

    // 反射平面上的点在镜像相机与主相机拥有相同的投影。先还原到平面，消除 TAA 抖动。
    let flat_clip=view.unjittered_clip_from_world*mesh.color;
    let screen=flat_clip.xy/flat_clip.w*vec2<f32>(0.5,-0.5)+vec2<f32>(0.5);
    let edge=min(screen,vec2<f32>(1.)-screen);
    let margin=smoothstep(0.,0.06,min(edge.x,edge.y));
    let ref_uv=screen+projected*p[9].w*0.26*margin;
    let reflection=textureSampleLevel(reflection_tex,clamp_sampler,ref_uv,0.).rgb;
    let refraction=transmitted(mesh.position,projected*p[9].z*p[10].x*fade.y);
    // 折射光在浅滩保留河床颜色，深处先吸收红光。岸边由实际遮挡深度限幅。
    let path=min(thickness,depth/max(0.24,abs(dot(mesh.world_normal,V))));
    let absorption=exp(-vec3<f32>(0.46,0.23,0.19)*path);
    let fogged=mix(pow(p[3].rgb,vec3<f32>(2.2))*sky_light,refraction,absorption);
    let grazing=1.-saturate(dot(N,V));
    let fresnel=0.02037+0.97963*pow(grazing,max(1.,p[7].x));
    let tint=textureSample(main_tex,repeat_sampler,flip_uv(mesh.uv*p[0].xy)+shift).rgb;
    let foam=textureSample(foam_tex,repeat_sampler,flip_uv(mesh.uv_b*p[1].xy)+shift*vec2<f32>(0.25,1.)).rgb;
    let color=mix(fogged,reflection,fresnel)*mix(vec3<f32>(1.),tint,p[8].w);
    let breaking=saturate(0.48+waves.x+waves.y+length(ring)*3.);
    let crest=(1.-fade.y)*smoothstep(0.52,0.86,foam.g+0.22*breaking);
    let surface=mix(color*pow(p[2].rgb,vec3<f32>(2.2)),foam*vec3<f32>(0.88,0.97,1.)*sky_light,crest);
    let variance=dot(dpdx(N),dpdx(N))+dot(dpdy(N),dpdy(N));
    var light=p[8].z;
    var spec=0.;
    if lights.n_directional_lights>0u {
        let sun=lights.directional_lights[0].direction_to_light;
        let shadow=fetch_directional_shadow(0u,mesh.world_position,mesh.world_normal,Z,mesh.position.xy);
        // 对亚像素波峰展宽高光并守恒亮度。
        let gloss=1./(1.+p[7].w*3.*variance);
        spec=pow(saturate(dot(normalize(V+sun),N)),max(2.,p[7].w*19.*gloss))*shadow*gloss*(1.-crest);
        light=max(light,dot(N,sun))*(0.62+0.38*shadow);
    }
    let rgb=surface*light+spec*p[4].rgb*sky_light;
    @if(DISTANCE_FOG) return apply_fog(fog,vec4<f32>(rgb,fade.x*p[2].a),mesh.world_position.xyz,view.world_position.xyz,mesh.position.xy);
    @else return vec4<f32>(rgb,fade.x*p[2].a);
}
