// 与 Bevy 共用深度裁剪、抖动、步数、级联阴影和曝光。
@if(!DENSITY_TEXTURE && !ATMOSPHERE)
fn jhsg_homogeneous_fog(
    pixel: vec2<f32>,
    start_view: vec3<f32>,
    direction_view: vec3<f32>,
    start_world: vec3<f32>,
    direction_world: vec3<f32>,
    stride: f32,
) -> vec4<f32> {
    let steps = volumetric_fog.step_count;
    let ortho = view.clip_from_view[3].w == 1.0;
    let last_sample = start_view + direction_view * f32(steps - 1u) * stride;
    let start_cluster = clustering::view_fragment_cluster_index(pixel, start_view.z, ortho);
    let end_cluster = clustering::view_fragment_cluster_index(pixel, last_sample.z, ortho);
    // 同一个像素沿视线依次经过相邻的深度格。含点光或聚光时仍用完整光照计算。
    for (var cell = min(start_cluster, end_cluster); cell <= max(start_cluster, end_cluster); cell++) {
        let range = clustering::unpack_clusterable_object_index_ranges(cell);
        if range.first_point_light_index_offset < range.first_rect_light_index_offset {
            return vec4(0.0, 0.0, 0.0, -1.0);
        }
    }

    let scattering = volumetric_fog.scattering;
    let density = volumetric_fog.density_factor;
    let extinction = volumetric_fog.absorption + scattering;
    let attenuation = exp(-stride * density * extinction);
    let tinted_fog = volumetric_fog.fog_color * volumetric_fog.light_tint;
    let inscattering = tinted_fog * exp(-density * volumetric_fog.bounding_radius * extinction)
        * scattering * density * stride * volumetric_fog.light_intensity * view.exposure;
    var remaining = 1.0;
    var color = vec3(0.0);
    var marched = false;
    for (var i = 0u; i < lights.n_directional_lights; i++) {
        let light = &lights.directional_lights[i];
        if ((*light).flags & DIRECTIONAL_LIGHT_FLAGS_VOLUMETRIC_BIT) == 0u {
            break;
        }
        marched = true;
        remaining = 1.0;
        let L = (*light).direction_to_light;
        let phase = henyey_greenstein(dot(normalize(L), direction_world));
        let light_color = (*light).color.rgb * phase * inscattering;
        let biased_start = start_world + (*light).shadow_depth_bias * L;
        var active_cascade = 0xffffffffu;
        var clip_start = vec4(0.0);
        var clip_stride = vec4(0.0);
        for (var step = 0u; step < steps && remaining >= 0.001; step++) {
            remaining *= attenuation;
            let distance = f32(step);
            let view_z = (start_view + direction_view * distance * stride).z;
            let cascade = get_cascade_index(i, view_z);
            if cascade != active_cascade {
                active_cascade = cascade;
                let clip_from_world = (*light).cascades[cascade].clip_from_world;
                // 射线在线性投影后仍是直线，仅切换阴影级联时重算矩阵乘法。
                clip_start = clip_from_world * vec4(biased_start, 1.0);
                clip_stride = clip_from_world * vec4(direction_world * stride, 0.0);
            }
            let clip = clip_start + clip_stride * distance;
            if clip.w > 0.0 {
                let ndc = clip.xyz / clip.w;
                if all(ndc.xy >= vec2(-1.0)) && ndc.z >= 0.0 && all(ndc <= vec3(1.0)) {
                    let uv = ndc.xy * vec2(0.5, -0.5) + vec2(0.5);
                    let shadow = sample_shadow_map_hardware(uv, ndc.z, i32((*light).depth_texture_base_index + cascade));
                    color += light_color * shadow * remaining;
                }
            }
        }
    }
    if !marched {
        for (var step = 0u; step < steps && remaining >= 0.001; step++) {
            remaining *= attenuation;
        }
    }
    if extinction > 0.0 {
        color += volumetric_fog.ambient_color * volumetric_fog.ambient_intensity
            * volumetric_fog.fog_color * (scattering / extinction) * (1.0 - remaining);
    }
    return vec4(color, 1.0 - remaining);
}
