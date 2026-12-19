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
    if steps == 0u {
        return vec4(0.0);
    }
    let view_stride = direction_view.z * stride;
    if view_stride >= 0.0 || lights.cluster_dimensions.w == 0u {
        return vec4(0.0, 0.0, 0.0, -1.0);
    }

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
    let final_transmission = pow(attenuation, f32(steps));
    if final_transmission < 0.001 {
        // 高密度雾仍沿用 Bevy 的逐步透射截止。
        return vec4(0.0, 0.0, 0.0, -1.0);
    }
    let tinted_fog = volumetric_fog.fog_color * volumetric_fog.light_tint;
    let inscattering = tinted_fog * exp(-density * volumetric_fog.bounding_radius * extinction)
        * scattering * density * stride * volumetric_fog.light_intensity * view.exposure;
    let clip_min = vec3(-1.0, -1.0, 0.0);
    let clip_max = vec3(1.0);
    var color = vec3(0.0);
    for (var i = 0u; i < lights.n_directional_lights; i++) {
        let light = &lights.directional_lights[i];
        if ((*light).flags & DIRECTIONAL_LIGHT_FLAGS_VOLUMETRIC_BIT) == 0u {
            break;
        }
        let L = (*light).direction_to_light;
        let phase = henyey_greenstein(dot(normalize(L), direction_world));
        let light_color = (*light).color.rgb * phase * inscattering;
        let biased_start = start_world + (*light).shadow_depth_bias * L;
        var first = 0u;
        // 视线深度单调增加，直接划出原来每个阴影级联覆盖的采样区间。
        for (var cascade = 0u; cascade <= (*light).num_cascades && first < steps; cascade++) {
            var end = steps;
            if cascade < (*light).num_cascades {
                let far = (*light).cascades[cascade].far_bound;
                end = u32(clamp(ceil((far + start_view.z) / -view_stride), f32(first), f32(steps)));
                // 校正恰落在分界附近的浮点舍入，沿用原有严格小于关系。
                if end > first && -(start_view.z + direction_view.z * f32(end - 1u) * stride) >= far {
                    end -= 1u;
                }
                if end < steps && -(start_view.z + direction_view.z * f32(end) * stride) < far {
                    end += 1u;
                }
            }
            let begin = first;
            first = end;
            if begin == end {
                continue;
            }
            let clip_from_world = (*light).cascades[cascade].clip_from_world;
            let clip_start = clip_from_world * vec4(biased_start, 1.0);
            let clip_stride = clip_from_world * vec4(direction_world * stride, 0.0);
            if clip_stride.w != 0.0 {
                return vec4(0.0, 0.0, 0.0, -1.0);
            }
            if clip_start.w <= 0.0 {
                continue;
            }

            // 正交阴影投影的 w 固定。两端都在同一裁剪平面外时，整个区间无贡献。
            let ndc_origin = clip_start.xyz / clip_start.w;
            let ndc_stride = clip_stride.xyz / clip_start.w;
            let first_ndc = ndc_origin + ndc_stride * f32(begin);
            let last_ndc = ndc_origin + ndc_stride * f32(end - 1u);
            let low = min(first_ndc, last_ndc);
            let high = max(first_ndc, last_ndc);
            if any(high < clip_min) || any(low > clip_max) {
                continue;
            }
            let inside = all(low >= clip_min) && all(high <= clip_max);
            let shadow_layer = i32((*light).depth_texture_base_index + cascade);
            var remaining = pow(attenuation, f32(begin));
            for (var step = begin; step < end; step++) {
                remaining *= attenuation;
                let ndc = ndc_origin + ndc_stride * f32(step);
                if inside || (all(ndc >= clip_min) && all(ndc <= clip_max)) {
                    let uv = ndc.xy * vec2(0.5, -0.5) + vec2(0.5);
                    color += light_color * sample_shadow_map_hardware(uv, ndc.z, shadow_layer) * remaining;
                }
            }
        }
    }
    if extinction > 0.0 {
        color += volumetric_fog.ambient_color * volumetric_fog.ambient_intensity
            * volumetric_fog.fog_color * (scattering / extinction) * (1.0 - final_transmission);
    }
    return vec4(color, 1.0 - final_transmission);
}
