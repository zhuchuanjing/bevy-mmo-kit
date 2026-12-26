use bevy::{
    asset::RenderAssetUsages,
    camera::CameraUpdateSystems,
    core_pipeline::{
        core_3d::{CORE_3D_DEPTH_FORMAT, main_opaque_pass_3d},
        schedule::{Core3d, Core3dSystems},
    },
    ecs::schedule::ApplyDeferred,
    pbr::{ScreenSpaceTransmission, main_transmissive_pass_3d},
    prelude::*,
    render::{
        RenderApp, RenderStartup,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_asset::RenderAssets,
        render_resource::{
            Extent3d, LoadOp, Operations, RenderPassDepthStencilAttachment, RenderPassDescriptor,
            StoreOp, TextureDimension, TextureId, TextureUsages,
        },
        renderer::{FlushCommands, RenderContext, RenderDevice, ViewQuery},
        texture::GpuImage,
        view::ViewDepthStencilTexture,
    },
};
use glow::HasContext;
use wasm_bindgen::JsCast;
use web_sys::{WebGl2RenderingContext, WebGlFramebuffer, WebGlTexture};
use wgpu::hal::{api::Gles, gles::TextureInner};

/// 挂在透射相机上，提供单采样的深度图。相机主通道沿用自身的 MSAA 设置。
#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct OpaqueDepthImage(pub Handle<Image>);

impl OpaqueDepthImage {
    pub fn create(images: &mut Assets<Image>) -> Self {
        let mut image = Image::new_uninit(
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            CORE_3D_DEPTH_FORMAT,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.usage =
            TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
        Self(images.add(image))
    }
}

pub(super) fn install(app: &mut App) {
    app.add_plugins(ExtractComponentPlugin::<OpaqueDepthImage>::default())
        .add_systems(PostUpdate, resize.after(CameraUpdateSystems));
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render
            .add_systems(RenderStartup, create_resolver)
            .add_systems(
                Core3d,
                (prepare_destination, ApplyDeferred, resolve)
                    .chain()
                    .after(main_opaque_pass_3d)
                    .before(main_transmissive_pass_3d)
                    .in_set(Core3dSystems::MainPass),
            );
    }
}

fn resize(cameras: Query<(&Camera, &OpaqueDepthImage)>, mut images: ResMut<Assets<Image>>) {
    for (camera, depth) in &cameras {
        let Some(size) = camera.physical_target_size() else {
            continue;
        };
        if images
            .get(&depth.0)
            .is_some_and(|image| image.size() != size)
            && let Some(mut image) = images.get_mut(&depth.0)
        {
            image.resize(Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            });
        }
    }
}

#[derive(Resource)]
struct Resolver {
    device: RenderDevice,
    read: glow::Framebuffer,
    draw: glow::Framebuffer,
    validated: Option<(TextureId, TextureId)>,
}

impl Drop for Resolver {
    fn drop(&mut self) {
        // 这两个帧缓冲由本插件创建，临时借用的 wgpu 纹理由 wgpu 释放。
        unsafe {
            if let Some(device) = self.device.wgpu_device().as_hal::<Gles>() {
                let gl = device.context().lock();
                gl.delete_framebuffer(self.read);
                gl.delete_framebuffer(self.draw);
            }
        }
    }
}

fn create_resolver(mut commands: Commands, device: Res<RenderDevice>) {
    // WebGL2 构建由 Gles 后端运行。仅创建帧缓冲句柄，保留现有绑定。
    let (read, draw) = unsafe {
        let hal = device
            .wgpu_device()
            .as_hal::<Gles>()
            .expect("WebGL2 深度解析缺少 GLES 设备");
        let gl = hal.context().lock();
        let read = gl
            .create_framebuffer()
            .expect("无法创建 WebGL2 深度读取帧缓冲");
        let draw = gl.create_framebuffer().unwrap_or_else(|err| {
            gl.delete_framebuffer(read);
            panic!("无法创建 WebGL2 深度写入帧缓冲 {err}");
        });
        (read, draw)
    };
    commands.insert_resource(Resolver {
        device: device.clone(),
        read,
        draw,
        validated: None,
    });
}

fn prepare_destination(
    view: ViewQuery<(&ViewDepthStencilTexture, &OpaqueDepthImage), With<ScreenSpaceTransmission>>,
    images: Res<RenderAssets<GpuImage>>,
    resolver: Res<Resolver>,
    mut context: RenderContext,
) {
    let (depth, target) = view.into_inner();
    let Some(image) = images.get(&target.0) else {
        return;
    };
    if depth.texture().size() != image.texture.size()
        || resolver
            .validated
            .is_some_and(|(_, dst)| dst == image.texture.id())
    {
        return;
    }
    // 先通过 wgpu 初始化目标，后续普通的纹理绑定不会把外部写入当作未初始化内容清掉。
    context
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("WebGL2 透射深度初始化"),
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &image.texture_view,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(0.),
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..default()
        });
}

fn resolve(
    view: ViewQuery<(&ViewDepthStencilTexture, &OpaqueDepthImage), With<ScreenSpaceTransmission>>,
    images: Res<RenderAssets<GpuImage>>,
    mut resolver: ResMut<Resolver>,
    mut flush: FlushCommands,
) {
    let (depth, target) = view.into_inner();
    let Some(image) = images.get(&target.0) else {
        return;
    };
    let source = depth.texture();
    let size = source.size();
    if size != image.texture.size() {
        return;
    }

    // 按顺序提交不透明绘制后，在同一个 WebGL 上下文中解析深度。队列顺序保证透射读到本帧结果。
    flush.flush();
    let pair = (source.id(), image.texture.id());
    let validate = resolver.validated != Some(pair);
    let read = resolver.read;
    let draw = resolver.draw;
    unsafe {
        let hal = resolver
            .device
            .wgpu_device()
            .as_hal::<Gles>()
            .expect("WebGL2 深度设备已失效");
        let src = source
            .as_hal::<Gles>()
            .expect("WebGL2 不透明深度纹理已失效");
        let dst = image
            .texture
            .as_hal::<Gles>()
            .expect("WebGL2 透射深度纹理已失效");
        let TextureInner::Texture { raw: target, .. } = dst.inner else {
            panic!("WebGL2 透射深度目标必须是单采样纹理");
        };
        let context = hal.context();
        let browser_gl = &context.webgl2_context;
        let gl = context.lock();
        let prev_read: Option<WebGlFramebuffer> =
            binding(browser_gl, glow::READ_FRAMEBUFFER_BINDING);
        let prev_draw: Option<WebGlFramebuffer> =
            binding(browser_gl, glow::DRAW_FRAMEBUFFER_BINDING);
        let scissor = gl.is_enabled(glow::SCISSOR_TEST);

        if validate {
            // 深度纹理由 texelFetch 读取，GLES 的默认线性过滤会让它采样不完整并返回零。
            let previous: Option<WebGlTexture> = binding(browser_gl, glow::TEXTURE_BINDING_2D);
            gl.bind_texture(glow::TEXTURE_2D, Some(target));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            browser_gl.bind_texture(glow::TEXTURE_2D, previous.as_ref());
        }

        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(read));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(draw));
        match src.inner {
            TextureInner::Renderbuffer { raw } => gl.framebuffer_renderbuffer(
                glow::READ_FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(raw),
            ),
            TextureInner::Texture { raw, .. } => gl.framebuffer_texture_2d(
                glow::READ_FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::TEXTURE_2D,
                Some(raw),
                0,
            ),
            _ => panic!("WebGL2 不透明深度来源必须是内部纹理或渲染缓冲"),
        }
        gl.framebuffer_texture_2d(
            glow::DRAW_FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::TEXTURE_2D,
            Some(target),
            0,
        );
        if validate {
            gl.read_buffer(glow::NONE);
            gl.draw_buffers(&[glow::NONE]);
            assert_eq!(
                gl.check_framebuffer_status(glow::READ_FRAMEBUFFER),
                glow::FRAMEBUFFER_COMPLETE,
                "WebGL2 不透明深度帧缓冲不完整"
            );
            assert_eq!(
                gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER),
                glow::FRAMEBUFFER_COMPLETE,
                "WebGL2 解析深度帧缓冲不完整"
            );
        }
        if scissor {
            gl.disable(glow::SCISSOR_TEST);
        }
        let width = size.width as i32;
        let height = size.height as i32;
        gl.blit_framebuffer(
            0,
            0,
            width,
            height,
            0,
            0,
            width,
            height,
            glow::DEPTH_BUFFER_BIT,
            glow::NEAREST,
        );
        if scissor {
            gl.enable(glow::SCISSOR_TEST);
        }
        // 解除附件，切图时帧缓冲不会额外持有上一张图的深度显存。
        gl.framebuffer_renderbuffer(
            glow::READ_FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::RENDERBUFFER,
            None,
        );
        gl.framebuffer_texture_2d(
            glow::DRAW_FRAMEBUFFER,
            glow::DEPTH_ATTACHMENT,
            glow::TEXTURE_2D,
            None,
            0,
        );
        browser_gl.bind_framebuffer(glow::READ_FRAMEBUFFER, prev_read.as_ref());
        browser_gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, prev_draw.as_ref());
    }
    resolver.validated = Some(pair);
}

fn binding<T: JsCast>(gl: &WebGl2RenderingContext, parameter: u32) -> Option<T> {
    // 浏览器把默认帧缓冲和空纹理绑定返回为 null，glow 只能查询已登记的句柄。
    let value = gl.get_parameter(parameter).expect("读取 WebGL2 绑定失败");
    if value.is_null() {
        None
    } else {
        Some(value.dyn_into().expect("WebGL2 绑定类型不符"))
    }
}
