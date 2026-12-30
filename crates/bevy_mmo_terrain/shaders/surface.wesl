@if(DISTANCE_FOG) import bevy_pbr::render::pbr_functions::apply_fog;
@if(DISTANCE_FOG) import bevy_pbr::render::mesh_view_bindings::fog;
@if(CONTACT_SHADOWS && DEPTH_PREPASS)
import bevy_pbr::render::pbr_functions::calculate_contact_shadow;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION) import bevy_pbr::render::mesh_view_bindings::screen_space_ambient_occlusion_texture;
import bevy_pbr::render::{forward_io::VertexOutput,mesh_view_bindings::{view,lights,globals},shadows::fetch_directional_shadow};
@if(SCENERY_SNOW) import bevy_mmo_environment::shaders::ground_weather::scenery_snow;
@if(WEATHER_ROOF) import bevy_mmo_environment::shaders::ground_weather::{sheltered,room_light};
@if(WEATHER_ROOF)
@group(constants::MATERIAL_BIND_GROUP) @binding(14) var roof: texture_2d<f32>;
@if(SCENERY_SNOW) {
    @group(constants::MATERIAL_BIND_GROUP) @binding(12) var snow_mask: texture_2d<f32>;
    @group(constants::MATERIAL_BIND_GROUP) @binding(13) var snow_sampler: sampler;
}
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var diffuse: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var repeat_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var detail: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var detail_sampler: sampler;
// Surface 的第二个向量为染色，Grass 的对应位置为地面范围，后接 37 个形变向量。
struct SurfaceUniforms {
    params: vec4<f32>,
    tint_or_ground: vec4<f32>,
    @if(FOLIAGE) contacts: array<vec4<f32>, 37>,
    @if(WEATHER_ROOF) snow: vec4<f32>,
    @if(WEATHER_ROOF) grid: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> cover: SurfaceUniforms;
@if(GRASS_COVERAGE || SURFACE_COVERAGE)
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var coverage: texture_2d<f32>;
@if(MICRO_SURFACE) {
    @group(constants::MATERIAL_BIND_GROUP) @binding(5) var micro: texture_2d_array<f32>;
    @group(constants::MATERIAL_BIND_GROUP) @binding(6) var micro_sampler: sampler;
}

@fragment
fn fragment(mesh:VertexOutput)->@location(0) vec4<f32>{
    let params=cover.params;
@if(!VERTEX_UVS_B)
    let tint=cover.tint_or_ground;
    var uv=mesh.uv;
    var alpha=1.;
@if(VERTEX_UVS_B) {
    // 原版瀑布只有主贴图，其余对象的第二组 UV 存储烘焙光照。
    let speed=select(0.,mesh.uv_b.y,mesh.uv_b.x < -1.5);
    uv.y-=fract(globals.time*speed);
}
@if(VERTEX_UVS_B && MAY_DISCARD) {
    let light_dx=dpdx(mesh.uv_b);
    let light_dy=dpdy(mesh.uv_b);
}
@if(VERTEX_UVS_B && MAY_DISCARD && (GRASS_COVERAGE || SURFACE_COVERAGE)) {
    // 只在遮罩确认像素保留后读取颜色。导数必须在裁切前计算。
    let mip_scale=exp2(view.mip_bias);
    let diffuse_dx=dpdx(uv)*mip_scale;
    let diffuse_dy=dpdy(uv)*mip_scale;
    if textureSampleBias(coverage,repeat_sampler,mesh.uv,view.mip_bias).r<params.x {discard;}
    let tex=textureSampleGrad(diffuse,repeat_sampler,uv,diffuse_dx,diffuse_dy);
}
@elif(SURFACE_COVERAGE && VERTEX_UVS_B && !MAY_DISCARD)
    let tex=vec4<f32>(textureSampleBias(diffuse,repeat_sampler,uv,view.mip_bias).rgb,textureSampleBias(coverage,repeat_sampler,uv,view.mip_bias).r);
@else
    let tex=textureSampleBias(diffuse,repeat_sampler,uv,view.mip_bias);
@if(SURFACE_PROP_ALPHA)
    alpha=tex.a;
@if(VERTEX_UVS_B && MAY_DISCARD) {
@if(!(GRASS_COVERAGE || SURFACE_COVERAGE))
    if tex.a<params.x{discard;}
    let lm=textureSampleGrad(detail,detail_sampler,mesh.uv_b,light_dx,light_dy);
}
@elif(VERTEX_UVS_B)
    let lm=textureSample(detail,detail_sampler,mesh.uv_b);
@if(!VERTEX_UVS_B) {
    // 在裁切前取得隐式导数。无高光图的衣物无需读取默认纹理。
    var gloss=0.;
    if params.y!=0. { gloss=textureSample(detail,detail_sampler,mesh.uv).r*params.y; }
}
@if(SURFACE_COVERAGE && MAY_DISCARD && !VERTEX_UVS_B)
    if textureSampleBias(coverage,repeat_sampler,mesh.uv,view.mip_bias).r<params.x {discard;}
@elif(MAY_DISCARD && !VERTEX_UVS_B)
    if tex.a<params.x{discard;}
    // 植被叶隙已经裁切。只给实际覆盖的像素计算照明与视角。
    let to_eye=view.world_position.xyz-mesh.world_position.xyz;
    let distance2=max(dot(to_eye,to_eye),0.000001);
    let inv_distance=inverseSqrt(distance2);
    let V=to_eye*inv_distance;
    let eye_distance=distance2*inv_distance;
    let N=normalize(mesh.world_normal);
    let depth=(view.view_from_world * mesh.world_position).z;
    var sun=vec3<f32>(0.35,0.71,-0.61);
    var shadow=1.;
    if lights.n_directional_lights>0u {
        sun=lights.directional_lights[0].direction_to_light;
        shadow=fetch_directional_shadow(0u,mesh.world_position,N,depth,mesh.position.xy);
@if(CONTACT_SHADOWS && DEPTH_PREPASS) {
        let proximity=1.-smoothstep(4.,9.,-depth);
        if proximity>0. && shadow>0.12 {
            let local_shadow=calculate_contact_shadow(mesh.world_position.xyz,mesh.position.xy,sun,4u);
            shadow*=mix(1.,local_shadow,0.58*proximity);
        }
}
    }
    var color=tex.rgb;
@if(WEATHER_ROOF) {
    let interior_fill=room_light(lights.ambient_color.rgb,N.y);
    let inside=(interior_fill.x>0. || cover.snow.x>0.) && sheltered(roof,cover.grid,mesh.world_position.xyz);
}
@if(VERTEX_UVS_B) {
    let fall_dx=dpdx(mesh.uv)*vec2<f32>(2.,1.)*exp2(view.mip_bias);
    let fall_dy=dpdy(mesh.uv)*vec2<f32>(2.,1.)*exp2(view.mip_bias);
    let indirect=clamp(pow(lm.rgb*lm.a*8.,vec3<f32>(2.2)),vec3<f32>(0.2),vec3<f32>(2.1));
    let illumination=select(vec3<f32>(1.),indirect,mesh.uv_b.x>=0.);
    var lit_normal=N;
    var slope_mask=0.;
    var specular=0.;
@if(MICRO_SURFACE) {
    let world=mesh.world_position.xyz;
    let px=dpdx(world);
    let py=dpdy(world);
    let dx=dpdx(uv);
    let dy=dpdy(uv);
    let fade=1.-smoothstep(6.,26.,eye_distance);
    let axis_v=cross(py,N);
    let axis_u=cross(N,px);
    let det=dot(px,axis_v);
    if fade>0. && abs(det)>0.000001 {
        let layer=select(0,2,tex.r>tex.b*1.65 && tex.r>tex.g*1.14);
        let sample=textureSampleGrad(micro,micro_sampler,uv*4.,layer,dx*4.,dy*4.);
        let roughness=sample.b*sample.b;
        let slope=(sample.rg*2.-1.);
        let screen_dx=dot(slope,dx);
        let screen_dy=dot(slope,dy);
        let gradient=(screen_dx*axis_v+screen_dy*axis_u)/det;
        // 从实际 UV 导数重建切面，兼容缺失切线的建筑网格。
        let limit=min(1.,1.8*inverseSqrt(max(dot(gradient,gradient),0.000001)));
        lit_normal=normalize(N-gradient*(limit*fade));
        let h=normalize(V+sun);
        specular=pow(max(0.,dot(lit_normal,h)),max(2.,2./(roughness*roughness)-2.))*0.027*fade;
        slope_mask=(1.-sample.a)*fade;
    }
}
@if(FOLIAGE)
    let diffuse_light=abs(dot(lit_normal,sun));
@else
    let diffuse_light=max(0.,dot(lit_normal,sun));
    @if(SCENERY_SNOW) {
        var snow_layer=0.;
        if !inside && cover.snow.x>0. {
            let snow_position=mesh.world_position.xyz;
            let pattern=textureSampleLevel(snow_mask,snow_sampler,snow_position.xz*0.46+snow_position.y*vec2<f32>(0.19,-0.08),0.).rg;
            @if(FOLIAGE) {
                let crown=params.w<0.;
                let leaf_body=smoothstep(0.35,0.90,tex.a);
                let support=select((1.-smoothstep(0.27,0.86,mesh.uv.y))*leaf_body,leaf_body,crown);
                let coat=scenery_snow(color,snow_position,N.y,support,cover.snow.x,pattern,crown,!crown);
            }
            @else {
                let relief=clamp(0.65+0.35*dot(tex.rgb,vec3<f32>(0.21,0.72,0.07))+0.25*slope_mask,0.,1.);
                let coat=scenery_snow(color,snow_position,N.y,relief,cover.snow.x*cover.snow.w,pattern,false,false);
            }
            color=coat.rgb;
            snow_layer=coat.a;
        }
    }
    let hemi=saturate(0.5+0.5*lit_normal.y);
    let bounce=mix(vec3<f32>(0.58,0.49,0.40),vec3<f32>(0.73,0.84,1.04),hemi);
    let ambient=mix(bounce,vec3<f32>(1.16,1.065,0.93),shadow);
    let relief=select(0.78+0.38*diffuse_light,0.90+0.20*diffuse_light,mesh.uv_b.x>=0.);
    color*=illumination*mesh.color.rgb*ambient*relief*(1.-0.65*slope_mask);
    color+=shadow*diffuse_light*specular;
@if(FOLIAGE) {
        // 叶片两面散射。透光随日照和视线增强，树荫中的叶子保留冷色层次。
        let through=saturate(dot(-V,sun));
        let edge=1.-saturate(abs(dot(N,V)));
        let scatter=(0.062+0.93*through*through*through+0.24*edge*edge)*(0.17+0.83*shadow);
        let pigment=select(vec3<f32>(1.,1.,0.52),vec3<f32>(1.,0.61,0.48),params.w == -2. && tex.r>tex.g);
        color+=tex.rgb*mesh.color.rgb*pigment*scatter;
@if(SCENERY_SNOW)
        color-=tex.rgb*mesh.color.rgb*pigment*scatter*snow_layer*0.7;
        color*=mix(vec3<f32>(0.73,0.87,1.09),vec3<f32>(1.10,1.055,0.97),shadow);
}
    if params.w == -3. {
        // 仅灯笼红纸透出暖光，排除木梁、铜箍及背景。
        let paper=smoothstep(0.12,0.53,tex.r-max(tex.g,tex.b)*2.);
        let pulse=0.96+0.04*sin(globals.time*3.4+mesh.world_position.x);
        color+=vec3<f32>(0.58,0.106,0.019)*paper*pulse*(1.-0.50*shadow);
    }
    if mesh.uv_b.x < -1.5 {
        // 贴图透明度保留原水帘轮廓。窄水丝沿同一方向错速下落，只调制帘内的透光和泡沫。
        let flow=mesh.uv*vec2<f32>(2.,1.)+vec2<f32>(0.37,0.23-fract(globals.time*mesh.uv_b.y*1.28));
@if(SURFACE_COVERAGE && !MAY_DISCARD)
        let strand=textureSampleGrad(coverage,repeat_sampler,flow,fall_dx,fall_dy).r;
@else
        let strand=textureSampleGrad(diffuse,repeat_sampler,flow,fall_dx,fall_dy).a;
        let stream=smoothstep(0.16,0.81,tex.a*0.78+strand*0.42);
        color*=mix(vec3<f32>(0.56,0.86,1.),vec3<f32>(1.35,1.38,1.38),stream);
        color+=vec3<f32>(0.52,0.67,0.74)*stream*strand;
        alpha=tex.a*(0.68+0.32*stream);
    }
}
@if(!VERTEX_UVS_B) {
    // 经典版 CharactorSpecularCutout 使用红通道控制高光强度。

    let ndh=saturate(dot(N,normalize(V+sun)));
    if params.z<0. {
        // 漫射在线性空间计算。以原高光遮罩区分布料和金属绣边。
        let metal=smoothstep(0.16,0.68,gloss);
        let facing=abs(dot(N,V));
        let grazing=1.-saturate(facing);
        let wrap=saturate((dot(N,sun)+0.24)*0.81);
        let sky=saturate(0.5+N.y*0.5);
        let indirect=mix(vec3<f32>(0.56,0.435,0.36),vec3<f32>(0.86,0.96,1.12),sky);
        let direct=vec3<f32>(0.94,0.86,0.72)*(shadow*wrap);
        // 逆光沿布料边缘散射，金属扣饰使用更窄的高光。
        let sheen=grazing*grazing*(0.19+0.42*wrap*shadow)*(1.-metal);
        var highlight=0.;
        if gloss!=0. { highlight=pow(ndh,mix(24.,94.,metal))*gloss*mix(0.82,2.1,metal)*shadow; }
        color=tex.rgb*(indirect+direct)+sheen*sqrt(tex.rgb)+highlight*vec3<f32>(1.,0.94,0.81);
    } else {
        var spec=0.;
        if gloss!=0. { spec=pow(ndh,60.)*8.*gloss; }
        let ambient=vec3<f32>(0.7754,0.7942,0.8881);
        let key=vec3<f32>(0.9946,1.,0.806)*0.45*shadow;
        let albedo=pow(max(tex.rgb,vec3<f32>(0.)),vec3<f32>(1./2.2));
        color=pow(ambient*albedo+key*(max(dot(N,sun),0.)*albedo+spec*vec3<f32>(0.816,0.863,1.)),vec3<f32>(2.2));
    }
}
@if(SCREEN_SPACE_AMBIENT_OCCLUSION) {
    let screen=vec2<i32>(mesh.position.xy-view.main_pass_viewport.xy);
    let visibility=textureLoad(screen_space_ambient_occlusion_texture,screen,0i).r;
    color*=mix(0.28,1.,visibility);
}
// 环境光调节烘焙材质，放在角色自发光和技能高亮之前。
    var sky_light=min(lights.ambient_color.rgb/80.,vec3<f32>(1.));
@if(WEATHER_ROOF)
    if inside { sky_light+=interior_fill; }
    color*=sky_light;
@if(!VERTEX_UVS_B) {
    let edge=clamp(1.-abs(dot(N,V)),0.,1.);
    let rim=edge*edge;
    // 环境系统从日光到月光逐渐降低红蓝比。只在角色材质补柔光，不改变地表和建筑。
    // 沿视线和上半球提亮面部与衣料，保留原有明暗分区，高光和技能描边由后续逻辑处理。
    let sky=lights.ambient_color.rgb;
    let night=1.-smoothstep(0.51,0.97,sky.r/max(sky.b,0.001));
    let fill=0.46+0.54*saturate(dot(N,V)*0.78+0.36*N.y+0.22);
    color+=night*(tex.rgb*vec3<f32>(0.27,0.245,0.207)*fill+sqrt(max(tex.rgb,vec3<f32>(0.)))*vec3<f32>(0.048,0.077,0.135)*rim);
    if tint.w>0. {color=color*tint.rgb+tint.rgb*tint.w*(rim+0.04);}
    color+=params.w*vec3<f32>(1.,0.71,0.22)*(rim+0.075);
}
    @if(DISTANCE_FOG) return apply_fog(fog,vec4<f32>(color,alpha),mesh.world_position.xyz,view.world_position.xyz,mesh.position.xy);
    @else return vec4<f32>(color,alpha);
}
