import bevy_pbr::render::view_transformations::position_world_to_clip;
@if(PREPASS_PIPELINE)
import bevy_pbr::prepass::io::{Vertex,VertexOutput,decompress_vertex};
@else
import bevy_pbr::render::{forward_io::{Vertex,VertexOutput,decompress_vertex},mesh_view_bindings::globals};
@if(PREPASS_PIPELINE)
import bevy_render::globals::Globals;
@if(GRASS_BILLBOARD || LENS_BEND)
import bevy_pbr::render::mesh_view_bindings::view;

@if(PREPASS_PIPELINE)
@group(0) @binding(1) var<uniform> prepass_time: Globals;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> params: vec4<f32>;

struct GrassMotion {
    ground: vec4<f32>,
    contacts: array<vec4<f32>, 37>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> motion: GrassMotion;

// 每个角色的足迹用短胶囊覆盖。先剔除远端，再沿扫过的线段求离根部最近的位置。
// 沿尾迹衰减，压低草尖，离开后按宿主提供的弹性尾端回起。
fn brush(root:vec2<f32>,y:f32,flex:f32,start:u32)->vec3<f32>{
    let bounds=motion.contacts[32];
    if flex<=0. || any(root<bounds.xy) || any(root>bounds.zw) {return vec3<f32>(0.);}
    var bias=vec3<f32>(0.);
    for(var j=0u;j<16u;j+=2u){
        let head=motion.contacts[start+j];
        if head.w<=0. {break;}
        let delta=root-head.xz;
        if dot(delta,delta)>49. {continue;}
        let tail=motion.contacts[start+j+1u];
        let axis=tail.xz-head.xz;
        let t=clamp(dot(delta,axis)/max(0.0001,dot(axis,axis)),0.,1.);
        let away=delta-axis*t;
        let r2=dot(away,away);
        if r2>=head.w*head.w {continue;}
        let above=y-mix(head.y,tail.y,t);
        let vertical=smoothstep(-0.48,0.03,above)*(1.-smoothstep(tail.w-0.18,tail.w+0.15,above));
        let amount=(1.-smoothstep(0.02,head.w*head.w,r2))*vertical*flex*(1.-0.57*t*t);
        let side=vec2<f32>(-axis.y,axis.x);
        let dir=select(away,side,r2<0.0009);
        let move_xz=dir*inverseSqrt(max(dot(dir,dir),0.0001))*(head.w*0.75*amount);
        bias+=vec3<f32>(move_xz.x,-0.38*amount,move_xz.y);
    }
    return bias*inverseSqrt(max(1.,dot(bias,bias)*1.24));
}

// 草和树共享世界空间的阵风。高频摆动随叶片位置变化，根部固定。
fn sway(root:vec2<f32>,gain:f32,phase:f32,time:f32)->vec3<f32>{
@if(TREE_CROWN)
    let t=time*1.4;
@else
    let t=time*params.w*14.;
    let gust=sin(time*1.4-dot(root,vec2<f32>(0.36,0.27)));
    let flutter=sin(phase+2.63*t);
    return gain*vec3<f32>(gust+0.25*flutter,-0.12*gust*gust+0.08*flutter,0.56*gust-0.32*flutter);
}

// 仅主机位的视线内让叶片侧向分开。地面草从根部弯曲，枝叶沿世界坐标变形。
@if(LENS_BEND)
fn clear_lens(p:vec3<f32>, flex:f32, at:u32) -> vec3<f32> {
    let eye=motion.contacts[at];
    if eye.w==0. || any(abs(motion.contacts[33].xyz-view.world_position.xyz)>vec3<f32>(0.005)) {return vec3<f32>(0.);}
    let actor=motion.contacts[at+1u];
    let h=mix(1.,1.58,actor.w);
    let axis=actor.xyz+vec3<f32>(0.,h,0.)-eye.xyz;
    let v=p-eye.xyz;
    if dot(v,v)>dot(axis,axis)+9. {return vec3<f32>(0.);}
    let k=dot(v,axis)/max(dot(axis,axis),0.001);
    if k< -0.15 || k>1.1 {return vec3<f32>(0.);}
    let d=v-axis*k;
    let right=vec2<f32>(axis.z,-axis.x)*inverseSqrt(max(0.001,dot(axis.xz,axis.xz)));
    let side=dot(d.xz,right);
    let width=mix(1.22,1.52,actor.w);
    let amount=(1.-smoothstep(0.25,width,abs(side)))*(1.-smoothstep(h,h+0.75,abs(d.y)))*(1.-smoothstep(0.92,1.1,k))*smoothstep(-0.15,0.03,k)*flex;
    let shift=right*clamp(side*3.,-1.,1.)*amount;
    return vec3<f32>(shift.x,-0.85*amount,shift.y);
}

@vertex
fn vertex(input:Vertex)->VertexOutput{
    let v=decompress_vertex(input,input.instance_index);
    var root:vec2<f32>;
    var phase:f32;
    var gain:f32;
    var base=v.position;
    var out:VertexOutput;
    out.uv=v.uv;
    out.uv_b=v.uv_b;
@if(TREE_CROWN) {
    // 场景合批已将叶片顶点变换到世界空间。相同位置的 UV 接缝必须有相同位移。
    root=base.xz;
    phase=dot(base,vec3<f32>(1.87,2.22,1.12));
    let branch_tint=sin(dot(base,vec3<f32>(0.85,1.16,0.46)));
    gain=0.034+0.014*branch_tint;
// 纯深度和阴影预通道不提供顶点法线。
@if(!PREPASS_PIPELINE) {
    let top=saturate(0.53+0.39*v.normal.y+0.19*branch_tint);
    let fill=mix(vec3<f32>(0.53,0.66,0.79),vec3<f32>(1.24,1.13,0.95),top);
    out.color=vec4<f32>(v.color.rgb*fill,1.);
}
}
@else {
    // 按当前地图的原点与宽深还原根部，避免跨图后风相和斑块尺寸改变。
    root=(v.uv_b-vec2<f32>(0.,1.))*motion.ground.zw+motion.ground.xy;
@if(GRASS_BILLBOARD) {
    let to_camera=view.world_position.xz-root;
    let right=vec2<f32>(to_camera.y,-to_camera.x)*inverseSqrt(max(dot(to_camera,to_camera),0.000001));
    let side=root+(v.position.x-root.x)*right;
    base=vec3<f32>(side.x,v.position.y,side.y);
}
    let height=1.-v.uv.y;
    let seed=dot(root,vec2<f32>(11.79,27.41));
    phase=seed+dot(v.position.xz-root,vec2<f32>(1.3,2.1));
    gain=height*height*params.y*params.z*1.52;
    let lean=vec2<f32>(sin(seed),cos(seed*1.57));
    let tuft=v.color.a<0.5;
    let rise=select(0.09*cos(seed),0.17*cos(seed)+0.13*sin(phase),tuft);
    base+=vec3<f32>(lean.x*0.18*height,rise,lean.y*0.22*height)*height;
    // 同一片草地以疏密不同的叶扇错开轮廓。只在整簇草纹理内重复，花卉的 UV 不变。
    if tuft {
        base.y-=0.065*v.uv.y;
        out.uv.x=v.uv.x*(2.12+0.43*lean.x)+0.43*lean.y;
    }
    // 叶尖偏暖，叶根接受冷色漫反射。沿用地表相位，避免整片草同色。
    let leaf=mix(vec3<f32>(0.73,0.89,1.16),vec3<f32>(1.22,1.12,0.85),height);
    let meadow=sin(dot(root,vec2<f32>(0.72,-0.54)));
    let pigment=select(vec3<f32>(1.),vec3<f32>(0.90+0.24*meadow+0.12*lean.y,1.12,1.68-0.24*meadow),tuft);
    let light=(0.51+0.90*height)*(1.+0.15*lean.y+0.14*meadow);
    out.color=vec4<f32>(v.color.rgb*leaf*pigment*light,1.);
}
@if(PREPASS_PIPELINE)
    let time=prepass_time.time;
@else
    let time=globals.time;
@if(TREE_CROWN)
    let flex=0.44;
@else
    let flex=saturate(1.-v.uv.y)*saturate(1.-v.uv.y);
    let bend=sway(root,gain,phase,time)+brush(root,base.y,flex,0u);
@if(LENS_BEND)
    let lens=clear_lens(base,flex,33u);
@else
    let lens=vec3<f32>(0.);
    let p=base+bend+lens;
    out.world_position=vec4<f32>(p,1.);
    out.position=position_world_to_clip(p);
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    out.unclipped_depth=out.position.z;
    out.position.z=min(out.position.z,1.);
}
@if(!PREPASS_PIPELINE || NORMAL_PREPASS_OR_DEFERRED_PREPASS)
    out.world_normal=normalize(v.normal+bend*2.1);
@if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
@if(LENS_BEND)
    let old_lens=clear_lens(base,flex,35u);
@else
    let old_lens=vec3<f32>(0.);
    out.previous_world_position=vec4<f32>(base+sway(root,gain,phase,time-prepass_time.delta_time)+brush(root,base.y,flex,16u)+old_lens,1.);
}
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index=input.instance_index;
    return out;
}
