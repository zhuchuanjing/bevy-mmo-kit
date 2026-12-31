//! Metal 窗口先完成场景渲染，最后一趟合成时再向 Core Animation 取 drawable。

use super::{SurfaceData, create_surfaces, prepare_windows, screenshot};
use crate::{
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderSystems,
    camera::SortedCameras,
    renderer::RenderDevice,
    sync_world::MainEntity,
    texture::{OutputColorAttachment, TextureCache},
    view::{ViewTargetAttachments, prepare_view_attachments},
};
use bevy_app::SubApp;
use bevy_camera::{CameraOutputMode, ClearColor, NormalizedRenderTarget};
use bevy_ecs::system::SystemState;
use bevy_ecs::{prelude::*, schedule::ScheduleLabel};
use bevy_platform::collections::{HashMap, HashSet};
use bevy_window::{Window, WindowOccluded};
use wgpu::{CommandEncoder, TextureFormat, TextureUsages, util::TextureBlitter};

#[derive(ScheduleLabel, Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct AcquireDrawable;

#[derive(Resource, Default)]
struct OccludedWindows(HashSet<Entity>);

#[derive(Resource, Default)]
pub(crate) struct LateWindowTargets {
    frames: HashMap<Entity, OutputColorAttachment>,
    blitters: HashMap<TextureFormat, TextureBlitter>,
}

pub(super) fn install(render_app: &mut SubApp) {
    render_app
        .init_resource::<OccludedWindows>()
        .init_gpu_resource::<LateWindowTargets>()
        .add_systems(ExtractSchedule, extract_occlusion)
        .add_systems(Render, prepare_targets.in_set(RenderSystems::PrepareViews).after(create_surfaces).before(prepare_view_attachments))
        .add_systems(AcquireDrawable, prepare_windows);
}

fn extract_occlusion(mut events: Extract<MessageReader<WindowOccluded>>, windows: Extract<Query<(), With<Window>>>, mut occluded: ResMut<OccludedWindows>) {
    occluded.0.retain(|window| windows.contains(*window));
    for event in events.read() {
        if event.occluded {
            occluded.0.insert(event.window);
        } else {
            occluded.0.remove(&event.window);
        }
    }
}

fn prepare_targets(
    cameras: Res<SortedCameras>,
    windows: Query<(MainEntity, &SurfaceData)>,
    occluded: Res<OccludedWindows>,
    device: Res<RenderDevice>,
    mut cache: ResMut<TextureCache>,
    mut targets: ResMut<LateWindowTargets>,
    mut attachments: ResMut<ViewTargetAttachments>,
) {
    targets.frames.clear();

    for camera in &cameras.0 {
        let Some(target @ NormalizedRenderTarget::Window(window)) = &camera.target else {
            continue;
        };
        let window = window.entity();
        if !matches!(camera.output_mode, CameraOutputMode::Write { .. }) || occluded.0.contains(&window) || targets.frames.contains_key(&window) {
            continue;
        }
        let Some((_, surface)) = windows.iter().find(|(entity, _)| entity.entity() == window) else {
            continue;
        };
        let format = surface.texture_view_format.unwrap_or(surface.configuration.format);
        let texture = cache.get(
            &device,
            wgpu::TextureDescriptor {
                label: Some("metal-window-composite"),
                size: wgpu::Extent3d { width: surface.configuration.width, height: surface.configuration.height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let attachment = OutputColorAttachment::new(texture.default_view, format);
        attachments.insert(target.clone(), attachment.clone());
        targets.frames.insert(window, attachment);
        targets.blitters.entry(format).or_insert_with(|| TextureBlitter::new(device.wgpu_device(), format));
    }
}

pub(crate) fn encode(world: &World, state: &mut SystemState<screenshot::SubmitScreenshotCommandsState>, encoder: &mut CommandEncoder) {
    let Some(targets) = world.get_resource::<LateWindowTargets>() else {
        return;
    };
    let device = world.resource::<RenderDevice>().wgpu_device();
    let clear_color = world.resource::<ClearColor>().0.to_linear();
    let windows = state.get(world).unwrap();
    for (entity, window) in &windows {
        let Some(destination) = &window.swap_chain_texture_view else {
            continue;
        };
        let attachment = targets.frames.get(&entity.entity());
        if let Some(attachment) = attachment.filter(|attachment| attachment.needs_present()) {
            targets.blitters[&attachment.view_format].copy(device, encoder, &attachment.view, destination);
        } else if window.needs_initial_present {
            // 没有相机的窗口在第一次呈现前仍需清屏。截图帧随后由原截图管线覆盖。
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("metal-window-initial-clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: destination,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear_color.into()), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
        }
    }
}
