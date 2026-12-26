//! 复用不透明绘制的深度，供在其之后读取深度的前向透射材质使用。

use bevy::{
    core_pipeline::{
        core_3d::{DEPTH_PREPASS_TEXTURE_SUPPORTED, main_opaque_pass_3d},
        prepass::{
            DeferredPrepass, DepthPrepassDoubleBuffer, MotionVectorPrepass, NormalPrepass,
            ViewPrepassTextures,
        },
        schedule::{Core3d, Core3dSystems},
    },
    ecs::schedule::ApplyDeferred,
    pbr::{ScreenSpaceTransmission, main_transmissive_pass_3d},
    prelude::*,
    render::{
        RenderApp,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        occlusion_culling::OcclusionCulling,
        renderer::{RenderContext, ViewQuery},
        view::ViewDepthStencilTexture,
    },
};

#[cfg(all(feature = "webgl-web", target_arch = "wasm32"))]
pub use super::opaque_depth_gl::OpaqueDepthImage;

#[derive(Component)]
struct TransmissionDepth(ViewPrepassTextures);

/// 对只为透射材质采集深度的相机启用晚取样。相机仍须声明 Bevy 的 DepthPrepass。
/// 材质不得在不透明通道中读取本帧快照。其他相机和法线、运动矢量及延迟预通道沿用原调度。
#[derive(Component, Clone, Copy, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct ReuseOpaqueDepth;

pub struct OpaqueDepthPlugin;

impl Plugin for OpaqueDepthPlugin {
    fn build(&self, app: &mut App) {
        if !DEPTH_PREPASS_TEXTURE_SUPPORTED {
            #[cfg(all(feature = "webgl-web", target_arch = "wasm32"))]
            super::opaque_depth_gl::install(app);
            return;
        }
        app.add_plugins(ExtractComponentPlugin::<ReuseOpaqueDepth>::default());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(
                Core3d,
                (
                    (defer_depth, ApplyDeferred)
                        .chain()
                        .before(Core3dSystems::Prepass),
                    copy_opaque_depth
                        .after(main_opaque_pass_3d)
                        .before(main_transmissive_pass_3d)
                        .in_set(Core3dSystems::MainPass),
                    (restore_depth, ApplyDeferred)
                        .chain()
                        .after(Core3dSystems::MainPass),
                ),
            );
        }
    }
}

fn defer_depth(
    mut commands: Commands,
    view: ViewQuery<
        &ViewPrepassTextures,
        (
            With<ReuseOpaqueDepth>,
            With<ScreenSpaceTransmission>,
            Without<DeferredPrepass>,
            Without<DepthPrepassDoubleBuffer>,
            Without<MotionVectorPrepass>,
            Without<NormalPrepass>,
            Without<OcclusionCulling>,
        ),
    >,
) {
    let view_entity = view.entity();
    if view.into_inner().depth.is_none() {
        return;
    }
    commands
        .entity(view_entity)
        .queue(|mut entity: EntityWorldMut| {
            if let Some(textures) = entity.take::<ViewPrepassTextures>() {
                entity.insert(TransmissionDepth(textures));
            }
        });
}

fn copy_opaque_depth(
    view: ViewQuery<(&ViewDepthStencilTexture, &TransmissionDepth)>,
    mut ctx: RenderContext,
) {
    let (opaque, transmission) = view.into_inner();
    if let Some(depth) = &transmission.0.depth {
        ctx.command_encoder().copy_texture_to_texture(
            opaque.texture().as_image_copy(),
            depth.texture.texture.as_image_copy(),
            transmission.0.size,
        );
    }
}

fn restore_depth(mut commands: Commands, view: ViewQuery<&TransmissionDepth>) {
    commands
        .entity(view.entity())
        .queue(|mut entity: EntityWorldMut| {
            if let Some(TransmissionDepth(textures)) = entity.take::<TransmissionDepth>() {
                entity.insert(textures);
            }
        });
}
