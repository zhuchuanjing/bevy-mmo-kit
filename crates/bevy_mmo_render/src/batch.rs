//! Prepare prepass textures concurrently with Metal drawable acquisition.

#[cfg(target_os = "macos")]
pub fn drawable_enabled() -> bool {
    std::env::var("BEVY_MMO_MAC_DRAWABLE_OVERLAP")
        .as_deref() == Ok("1")
}

#[cfg(target_os = "macos")]
pub fn prepare_during_drawable_wait(app: &mut bevy::app::App) {
    use bevy::{
        core_pipeline::core_3d::prepare_prepass_textures,
        ecs::schedule::ScheduleCleanupPolicy,
        prelude::*,
        render::{Render, RenderApp, RenderSystems, view::prepare_view_targets},
    };

    let Some(render) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    if let Err(error) = render.world_mut().try_schedule_scope(Render, |world, schedule| {
        // 深度、法线和运动矢量预通道纹理只依赖已提取的摄像机和视图尺寸。
        // 让前置纹理准备与原生窗口取 drawable 并行，资源仍在原来的绘制阶段使用。
        match schedule.remove_systems_in_set(
            prepare_prepass_textures,
            world,
            ScheduleCleanupPolicy::RemoveSystemsOnly,
        ) {
            Ok(1) => {
                schedule.add_systems(
                    prepare_prepass_textures.in_set(RenderSystems::PrepareViews).before(prepare_view_targets),
                );
            }
            result => warn!("无法调整 Mac 预通道纹理准备时序，移除结果 {result:?}"),
        }
    }) {
        warn!("无法读取 Mac 渲染调度，{error}");
    }
}
