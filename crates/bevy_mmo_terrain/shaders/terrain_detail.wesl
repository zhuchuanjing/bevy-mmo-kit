@if(DISTANCE_FOG) import bevy_pbr::render::pbr_functions::apply_fog;
@if(DISTANCE_FOG) import bevy_pbr::render::mesh_view_bindings::fog;
@if(CONTACT_SHADOWS && DEPTH_PREPASS)
import bevy_pbr::render::pbr_functions::calculate_contact_shadow;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION) import bevy_pbr::render::mesh_view_bindings::screen_space_ambient_occlusion_texture;
import bevy_pbr::render::{forward_io::VertexOutput,mesh_view_bindings::{view,lights},shadows::fetch_directional_shadow};
@if(TERRAIN_WEATHER) import bevy_mmo_environment::shaders::ground_weather::{ground_surface_with_mask,sheltered,room_light};
@if(TERRAIN_WEATHER) import bevy_pbr::render::mesh_view_bindings::globals;
@if(TERRAIN_WEATHER)
{
    @group(constants::MATERIAL_BIND_GROUP) @binding(14) var roof: texture_2d<f32>;
    @group(constants::MATERIAL_BIND_GROUP) @binding(12) var snow_mask: texture_2d<f32>;
    @group(constants::MATERIAL_BIND_GROUP) @binding(13) var snow_sampler: sampler;
}
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var layers: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var tile_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var weights: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var map_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var baked: texture_2d<f32>;
struct TerrainUniforms {
    @if(TERRAIN_GROUPS) tiles: array<vec4<f32>,12>,
    @if(!TERRAIN_GROUPS) scales: array<vec4<f32>,3>,
    player: vec4<f32>,
    @if(TERRAIN_GROUPS) origins: array<vec4<f32>,6>,
    @if(!TERRAIN_GROUPS) scales_y: array<vec4<f32>,3>,
    @if(TERRAIN_WEATHER) ground_weather: vec4<f32>,
    @if(TERRAIN_WEATHER) roof_grid: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> terrain: TerrainUniforms;
@if(TERRAIN_GROUPS)
@group(constants::MATERIAL_BIND_GROUP) @binding(9) var small_layers: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var micro: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var micro_sampler: sampler;
@if(TERRAIN_FOURTH_BLEND) {
    struct FourthBlendUniforms {
        scales_extra: vec4<f32>,
        scales_extra_y: vec4<f32>,
    }
    @group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> fourth_blend: FourthBlendUniforms;
}

// 每个投影面在相机所在的整数周期起算，保留原铺贴相位和采样梯度。
fn repeat_uv(position: vec2<f32>, eye: vec2<f32>, scale: vec2<f32>, frequency: vec2<f32>) -> vec2<f32> {
    @if(WEBGL2) {
        let origin = round(eye * frequency) * scale;
        return fract((position - origin) * frequency);
    }
    @else return position * frequency;
}

struct GroundProjection {
    position: vec3<f32>,
    dx: vec3<f32>,
    dy: vec3<f32>,
    weights: vec3<f32>,
}

fn ground_projection(position: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, normal: vec3<f32>) -> GroundProjection {
    // 平缓面保留原 XZ 铺贴。顺着陡坡改用侧向投影，并在交界保留连续的纹理覆盖。
    let side = 1. - smoothstep(0.76, 0.90, normal.y);
    let x_axis = smoothstep(-0.10, 0.10, abs(normal.x) - abs(normal.z));
    return GroundProjection(position, dx, dy, vec3<f32>(side * x_axis, 1. - side, side * (1. - x_axis)));
}

fn ground_sample(tex: texture_2d_array<f32>, samp: sampler, layer: i32, scale: vec2<f32>, frequency: vec2<f32>, offset: vec2<f32>, p: GroundProjection) -> vec4<f32> {
    let eye = view.world_position;
    if p.weights.y == 1. {
        return textureSampleGrad(tex, samp, repeat_uv(p.position.xz + offset, eye.xz, scale, frequency), layer, p.dx.xz * frequency, p.dy.xz * frequency);
    }
    var color = vec4<f32>(0.);
    if p.weights.y > 0. {
        color += p.weights.y * textureSampleGrad(tex, samp, repeat_uv(p.position.xz + offset, eye.xz, scale, frequency), layer, p.dx.xz * frequency, p.dy.xz * frequency);
    }
    if p.weights.x > 0. {
        color += p.weights.x * textureSampleGrad(tex, samp, repeat_uv(p.position.yz + offset, eye.yz, scale, frequency), layer, p.dx.yz * frequency, p.dy.yz * frequency);
    }
    if p.weights.z > 0. {
        color += p.weights.z * textureSampleGrad(tex, samp, repeat_uv(p.position.xy + offset, eye.xy, scale, frequency), layer, p.dx.xy * frequency, p.dy.xy * frequency);
    }
    return color;
}

@if(!TERRAIN_GROUPS)
fn layer_color(layer:i32, weight:f32, scale:f32, p:GroundProjection)->vec3<f32>{
    // 每层使用固定的数组索引，权重为零时不取样。
    if weight>0. {
@if(TERRAIN_FOURTH_BLEND) {
        var tile_scale=vec2<f32>(scale);
        if layer>=12 {
            tile_scale.y=fourth_blend.scales_extra_y[layer-12];
        }
@if(TERRAIN_AXIS_SCALE) {
        if layer<12 {
            tile_scale.y=terrain.scales_y[layer/4][layer%4];
        }
}
}
@elif(TERRAIN_AXIS_SCALE)
        let tile_scale=vec2<f32>(scale,terrain.scales_y[layer/4][layer%4]);
@else
        let tile_scale=vec2<f32>(scale);
        return ground_sample(layers,tile_sampler,layer,tile_scale,1./tile_scale,vec2<f32>(0.),p).rgb*weight;
    }
    return vec3<f32>(0.);
}

@fragment
fn fragment(mesh:VertexOutput)->@location(0) vec4<f32>{
    let uv=mesh.uv;
    let world=mesh.world_position.xyz;
    let px=dpdx(world);
    let py=dpdy(world);
    let bias=exp2(view.mip_bias);
    let n=normalize(mesh.world_normal);
    let projection=ground_projection(world,px*bias,py*bias,n);
@if(TERRAIN_GROUPS) {
    let count=i32(textureNumLayers(weights));
    var blends:array<vec4<f32>,3>;
    for(var map_index=0; map_index<count; map_index++) {
        blends[map_index]=textureSampleLevel(weights,map_sampler,uv,map_index,0.);
    }
    var color=vec3<f32>(0.);
    var rock_weight=0.;
    for(var i=0; i<count*4; i++) {
        let weight=blends[i/4][i%4];
        let layer=terrain.tiles[i];
        if weight>0. && layer.z!=0. {
            let slot=i32(abs(layer.z))-1;
            let frequency=1./layer.xy;
@if(TERRAIN_OFFSETS) {
            let pair=terrain.origins[i/2];
            let offset=select(pair.xy,pair.zw,i%2==1);
}
@else
            let offset=vec2<f32>(0.);
            if layer.z>0. {
                color+=ground_sample(layers,tile_sampler,slot,layer.xy,frequency,offset,projection).rgb*weight;
            } else {
                color+=ground_sample(small_layers,tile_sampler,slot,layer.xy,frequency,offset,projection).rgb*weight;
            }
            rock_weight+=layer.w*weight;
        }
    }
    let stone=saturate(rock_weight);
}
@else {
    let blend0=textureSample(weights,map_sampler,uv,0);
    let blend1=textureSample(weights,map_sampler,uv,1);
    let blend2=textureSample(weights,map_sampler,uv,2);
    var color=layer_color(0,blend0.x,terrain.scales[0].x,projection)
        +layer_color(1,blend0.y,terrain.scales[0].y,projection)
        +layer_color(2,blend0.z,terrain.scales[0].z,projection)
        +layer_color(3,blend0.w,terrain.scales[0].w,projection)
        +layer_color(4,blend1.x,terrain.scales[1].x,projection)
        +layer_color(5,blend1.y,terrain.scales[1].y,projection)
        +layer_color(6,blend1.z,terrain.scales[1].z,projection)
        +layer_color(7,blend1.w,terrain.scales[1].w,projection)
        +layer_color(8,blend2.x,terrain.scales[2].x,projection)
        +layer_color(9,blend2.y,terrain.scales[2].y,projection);
@if(TERRAIN_EXTRA_LAYERS) {
    if terrain.scales[2].z>0. {
        color+=layer_color(10,blend2.z,terrain.scales[2].z,projection);
    }
    if terrain.scales[2].w>0. {
        color+=layer_color(11,blend2.w,terrain.scales[2].w,projection);
    }
}
@if(TERRAIN_FOURTH_BLEND) {
    let blend3=textureSample(weights,map_sampler,uv,3);
    if fourth_blend.scales_extra.x>0. {
        color+=layer_color(12,blend3.x,fourth_blend.scales_extra.x,projection);
    }
    if fourth_blend.scales_extra.y>0. {
        color+=layer_color(13,blend3.y,fourth_blend.scales_extra.y,projection);
    }
    if fourth_blend.scales_extra.z>0. {
        color+=layer_color(14,blend3.z,fourth_blend.scales_extra.z,projection);
    }
    if fourth_blend.scales_extra.w>0. {
        color+=layer_color(15,blend3.w,fourth_blend.scales_extra.w,projection);
    }
}
    let stone=clamp(blend0.z+blend0.w+blend1.x+blend2.y,0.,1.);
}
    let lm=textureSample(baked,map_sampler,uv);
    let irradiance=clamp(pow(lm.rgb*lm.a*8.,vec3<f32>(2.2)),vec3<f32>(0.28),vec3<f32>(1.85));
    // 脚边接触阴影在树冠遮住直射光时仍然可见，随角色朝向旋转。
    let d=mesh.world_position.xz-terrain.player.xy;
    let local=vec2<f32>(dot(d,terrain.player.zw),dot(d,vec2<f32>(-terrain.player.w,terrain.player.z)));
    let halo=length(local*vec2<f32>(1.,1.32));
    let contact=(0.26+0.74*smoothstep(0.08,0.85,halo))*(0.62+0.38*smoothstep(0.04,0.34,halo));
    // 石缝沿用原烘焙纹理的凹凸，叶片和土粒使用独立的微表面斜率。
    let a=cross(py,n);
    let b=cross(n,px);
    let det=dot(px,a);
    let luminance=dot(color,vec3<f32>(0.2126,0.7152,0.0722));
    let leaf_cover=smoothstep(0.05,0.30,(color.g-max(color.r,color.b))/max(color.g,0.045));
    let rock=stone*(1.-leaf_cover);
    let height=luminance*0.035;
    let delta=(dpdx(height)*a+dpdy(height)*b)*sign(det)/max(0.000001,abs(det));
    let to_eye=view.world_position.xyz-world;
    let distance2=max(dot(to_eye,to_eye),0.000001);
    let inv_distance=inverseSqrt(distance2);
    let dist=distance2*inv_distance;
    let detail_fade=1.-smoothstep(8.,32.,dist);
    var roughness=0.81;
    var occlusion=1.;
    var micro_slope=vec2<f32>(0.);
    var litter_consistency=1.;
    if detail_fade>0. {
        var sample=vec4<f32>(0.);
        if rock>0. {
            sample+=rock*ground_sample(micro,micro_sampler,0,vec2<f32>(1./1.35),vec2<f32>(1.35),vec2<f32>(0.),projection);
        }
        if leaf_cover<1. && rock<1. {
            sample+=(1.-leaf_cover)*(1.-rock)*ground_sample(micro,micro_sampler,1,vec2<f32>(1./1.03),vec2<f32>(1.03),vec2<f32>(0.),projection);
        }
        if leaf_cover>0. {
            let litter=ground_sample(micro,micro_sampler,3,vec2<f32>(1./1.14),vec2<f32>(1.14),vec2<f32>(0.),projection);
            sample+=leaf_cover*(1.-rock)*litter;
            litter_consistency=smoothstep(0.84,0.91,litter.a);
        }
        roughness=mix(roughness,sample.b,detail_fade);
        occlusion=mix(1.,sample.a,detail_fade);
        micro_slope=(sample.rg*2.-1.)*detail_fade;
    }
    // 透视掠角和色差边缘会放大高度导数，限制坡度，远处淡出。
    let slope=delta*(rock*detail_fade*inverseSqrt(1.+dot(delta,delta)*4.));
    let projected=projection.weights;
    let grain=vec3<f32>(micro_slope.x*(1.-projected.x),dot(micro_slope,projected.xz),micro_slope.y*(1.-projected.z));
    var detail=normalize(n-slope-(grain-n*dot(n,grain))*0.88);
    // 保持原烘焙亮度，细节层以中灰为基准调制颗粒，阴面也保留石屑和土粒。
    color*=clamp(1.+(occlusion-1.+mix(0.115,0.13,leaf_cover)*detail_fade)*2.1,0.75,1.19);
    // 微遮蔽区露出带土色的叶缝，完整叶片沿用原地表色。让土和叶缘在逆光下仍分开。
    let litter_shadow=leaf_cover*detail_fade*(1.-litter_consistency);
    color*=vec3<f32>(1.)-litter_shadow*vec3<f32>(0.09,0.29,0.18);
    // 暗缝保留青苔，石面只在掠射角接收较亮的天光。
    let slab=rock*smoothstep(0.055,0.28,luminance);
    color*=1.+detail_fade*(0.32*slab-0.145*rock);
    // 石面反射偏暖的环境光，砖缝和潮湿泥土保留原有暗部。
    let dry=detail_fade*slab;
    color*=vec3<f32>(1.)+dry*vec3<f32>(0.12,0.065,-0.02);
    @if(TERRAIN_WEATHER) {
        var film=0.;
        let fill=room_light(lights.ambient_color.rgb,n.y);
        let wet=max(terrain.ground_weather.x,terrain.ground_weather.y)>0.;
        let inside=(wet || fill.x>0.) && sheltered(roof,terrain.roof_grid,world);
        if wet && !inside {
            var snow_map=vec2<f32>(0.5,0.);
            if terrain.ground_weather.y>0. {
                snow_map=textureSampleLevel(snow_mask,snow_sampler,world.xz*0.41,0.).rg;
            }
            let exposed=ground_surface_with_mask(color,detail,roughness,world,n.y,stone,dist,terrain.ground_weather.xyz,globals.time,snow_map);
            color=exposed.color;
            detail=exposed.normal;
            roughness=exposed.roughness;
            film=exposed.film;
        }
    }
    var specular=0.;
    var shade=vec3<f32>(contact);
    if lights.n_directional_lights>0u {
        let depth=(view.view_from_world*mesh.world_position).z;
        var shadow=fetch_directional_shadow(0u,mesh.world_position,n,depth,mesh.position.xy);
        let sun=lights.directional_lights[0].direction_to_light;
@if(CONTACT_SHADOWS && DEPTH_PREPASS) {
        let proximity=1.-smoothstep(4.,9.,-depth);
        if proximity>0. && shadow>0.12 {
            let local_shadow=calculate_contact_shadow(mesh.world_position.xyz,mesh.position.xy,sun,4u);
            shadow*=mix(1.,local_shadow,0.58*proximity);
        }
}
        let bump=dot(detail,sun)-dot(n,sun);
        let exposure=saturate(dot(n,sun));
        let sunlight=vec3<f32>(1.14,1.075,0.945)*(0.78+0.32*exposure+0.61*bump);
        let skylight=mix(vec3<f32>(0.47,0.44,0.42),vec3<f32>(0.57,0.66,0.82),saturate(detail.y));
        if detail_fade>0. {
            let facing=to_eye*inv_distance;
            let half_vector=normalize(facing+sun);
            let rough=max(0.22,roughness*roughness);
            let lobe=pow(max(dot(detail,half_vector),0.),max(2.,2./(rough*rough)-2.));
            let grazing=1.-saturate(dot(facing,detail));
            let reflected=slab*grazing*grazing*(1.-roughness)*0.065;
            specular=(shadow*max(dot(detail,sun),0.)*lobe*0.055+reflected*contact)*detail_fade;
            @if(TERRAIN_WEATHER) {
                let fresnel=0.02+0.98*pow(grazing,5.);
                specular+=film*detail_fade*(contact*fresnel*0.20+0.14*shadow*max(dot(detail,sun),0.)*lobe);
            }
        }
        shade*=mix(skylight*(1.+0.32*bump),sunlight,shadow);
    }
@if(SCREEN_SPACE_AMBIENT_OCCLUSION) {
    let screen=vec2<i32>(mesh.position.xy-view.main_pass_viewport.xy);
    let visibility=textureLoad(screen_space_ambient_occlusion_texture,screen,0i).r;
    color*=mix(0.28,1.,visibility);
}
    // 烘焙光照保留原分布。实时环境光以 Bevy 默认的 80 cd/m² 为参考。
    var sky_light=min(lights.ambient_color.rgb/80.,vec3<f32>(1.));
    @if(TERRAIN_WEATHER)
    if inside { sky_light+=fill; }
    let lit=vec4<f32>((color*irradiance*shade+vec3<f32>(specular))*sky_light,1.);
    @if(DISTANCE_FOG) return apply_fog(fog,lit,mesh.world_position.xyz,view.world_position.xyz,mesh.position.xy);
    @else return lit;
}
