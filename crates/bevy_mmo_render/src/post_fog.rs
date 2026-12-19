use bevy::{asset::io::embedded::EmbeddedAssetRegistry, log::warn, prelude::App};
use std::path::Path;

pub fn optimize_shader(app: &App, measure_intervals: bool) {
    let registry = app.world().resource::<EmbeddedAssetRegistry>();
    let path = Path::new("bevy_pbr/volumetric_fog/volumetric_fog.wesl");
    let Some(asset) = registry.remove_asset(path) else {
        warn!("Bevy 的体积雾着色器路径已变化，本轮未启用均匀雾计算优化");
        return;
    };
    let marker = "    // If we have a density texture, transform to its local space.";
    let shader = match std::str::from_utf8(asset.value()) {
        Ok(source) if source.matches(marker).count() == 1 => {
            let fast_path = "
    @if(!DENSITY_TEXTURE && !ATMOSPHERE) {
        let homogeneous = jhsg_homogeneous_fog(position.xy, start_pos_view, Rd_view, Ro_world, Rd_world, step_size_world);
        if homogeneous.a >= 0.0 {
            return homogeneous;
        }
    }
";
            let (before, after) = source.split_once(marker).unwrap();
            let implementation =
                if measure_intervals { include_str!("../shaders/homogeneous_fog_intervals.wesl") } else { include_str!("../shaders/homogeneous_fog.wesl") };
            format!("{before}{fast_path}{marker}{after}\n{implementation}").into_bytes()
        }
        _ => {
            warn!("Bevy 的体积雾入口已变化，本轮未启用均匀雾计算优化");
            asset.value().to_vec()
        }
    };
    registry.insert_asset(path.to_owned(), path, shader);
}
