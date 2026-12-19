use bevy::{asset::io::embedded::EmbeddedAssetRegistry, log::warn, prelude::App};
use std::path::Path;

pub fn optimize_shader(app: &App) {
    let assets = app.world().resource::<EmbeddedAssetRegistry>();
    let path = Path::new("bevy_pbr/ssao/ssao.wesl");
    let Some(asset) = assets.remove_asset(path) else {
        warn!("Bevy 的环境遮蔽着色器路径已变化，本轮未启用双向取样优化");
        return;
    };

    let shader = std::str::from_utf8(asset.value()).ok().and_then(optimized_samples);
    if shader.is_none() {
        warn!("Bevy 的环境遮蔽着色器入口已变化，本轮未启用双向取样优化");
    }
    assets.insert_asset(path.to_owned(), path, shader.map_or_else(|| asset.value().to_vec(), String::into_bytes));
}

fn optimized_samples(source: &str) -> Option<String> {
    let replacements = [
        (
            "    let pixel_position = reconstruct_view_space_position(pixel_depth, uv);",
            r"    let projection = view.view_from_clip;
    let center_clip = projection * vec4(uv.x * 2.0 - 1.0, 1.0 - 2.0 * uv.y, pixel_depth, 1.0);
    let pixel_position = center_clip.xyz / center_clip.w;
    let depth_axis = projection[2];
    let depth_delta = depth_axis.xyz - pixel_position * depth_axis.w;",
        ),
        (
            "        let sample_mul = vec2<f32>(omega.x, -omega.y) * sample_scale;",
            r"        let sample_mul = vec2<f32>(omega.x, -omega.y) * sample_scale;
        // 沿同一方向的两侧采样共享逆投影的线性部分。
        let sample_axis = 2.0 * (projection[0] * sample_mul.x - projection[1] * sample_mul.y);
        let sample_delta = sample_axis.xyz - pixel_position * sample_axis.w;
        let pixel_radius = length(sample_mul * view.main_pass_viewport.zw);",
        ),
        (
            r"            let sample_mip_level = clamp(log2(length(sample * view.main_pass_viewport.zw)) - 3.3, 0.0, 5.0); // https://github.com/GameTechDev/XeGTAO#memory-bandwidth-bottleneck
            let sample_position_1 = load_and_reconstruct_view_space_position(uv + sample, sample_mip_level);
            let sample_position_2 = load_and_reconstruct_view_space_position(uv - sample, sample_mip_level);

            let sample_difference_1 = sample_position_1 - pixel_position;
            let sample_difference_2 = sample_position_2 - pixel_position;",
            r"            let sample_mip_level = clamp(log2(pixel_radius * s) - 3.3, 0.0, 5.0);
            let sample_depths = vec2(
                textureSampleLevel(preprocessed_depth, linear_clamp_sampler, uv + sample, sample_mip_level).r,
                textureSampleLevel(preprocessed_depth, linear_clamp_sampler, uv - sample, sample_mip_level).r,
            ) - vec2(pixel_depth);
            let delta_w = vec2(center_clip.w) + vec2(s, -s) * sample_axis.w + sample_depths * depth_axis.w;
            let offset = s * sample_delta;
            let sample_difference_1 = (offset + sample_depths.x * depth_delta) / delta_w.x;
            let sample_difference_2 = (-offset + sample_depths.y * depth_delta) / delta_w.y;",
        ),
        (
            r"    var front_back_horizon = vec2(
        fast_acos(dot(normalize(delta_position), view_vec)),
        fast_acos(dot(normalize(delta_position_back_face), view_vec)),
    );",
            r"    let project = vec2(dot(delta_position, view_vec), dot(delta_position_back_face, view_vec));
    let norm_squared = vec2(dot(delta_position, delta_position), dot(delta_position_back_face, delta_position_back_face));
    let horizons = project * inverseSqrt(norm_squared);
    var front_back_horizon = vec2(fast_acos(horizons.x), fast_acos(horizons.y));",
        ),
    ];
    if replacements.iter().any(|(old, _)| source.matches(old).count() != 1) {
        return None;
    }
    Some(replacements.iter().fold(source.to_owned(), |shader, (old, new)| shader.replacen(old, new, 1)))
}
