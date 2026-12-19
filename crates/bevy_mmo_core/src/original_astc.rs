// 保留 KTX2 的真实宽高。仅处理 WebGPU 不能直接创建的非整块二维压缩贴图（ASTC 与 BC7）。
// 每一级用独立的临时纹理提交原始压缩块，逐像素读出有效范围。
// 通过 sRGB 附件写回，不重采样、不合成缺失的 mip，不改变 UI 像素坐标。
use bevy::{
    image::ImageSampler,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        render_asset::{ExtractedAssets, RenderAssets, prepare_assets},
        render_resource::DefaultImageSampler,
        renderer::{RenderDevice, RenderQueue},
        texture::GpuImage,
    },
};
use wgpu as gpu;

// atomics 构建下 wasm-bindgen 的 JsValue 不再实现 Send，wgpu 管线跨帧缓存需要与 Bevy 相同的 SendWrapper 包装。
#[cfg(all(target_family = "wasm", target_feature = "atomics"))]
type CachedPipeline = send_wrapper::SendWrapper<gpu::RenderPipeline>;
#[cfg(not(all(target_family = "wasm", target_feature = "atomics")))]
type CachedPipeline = gpu::RenderPipeline;

pub struct OriginalAstc;
impl Plugin for OriginalAstc {
    fn build(&self, app: &mut App) {
        app.sub_app_mut(RenderApp).add_systems(Render, upload.in_set(RenderSystems::PrepareAssets).before(prepare_assets::<GpuImage>));
    }
}
const SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let x=f32((id << 1u) & 2u);
    let y=f32(id & 2u);
    return vec4<f32>(x*2.0-1.0,y*2.0-1.0,0.0,1.0);
}
@fragment fn fs(@builtin(position) p:vec4<f32>)->@location(0) vec4<f32>{
    return textureLoad(src, vec2<i32>(p.xy), 0);
}"#;
fn pipeline(device: &gpu::Device) -> gpu::RenderPipeline {
    let shader = device.create_shader_module(gpu::ShaderModuleDescriptor { label: Some("原尺寸压缩贴图逐像素读取"), source: gpu::ShaderSource::Wgsl(SHADER.into()) });
    device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
        label: Some("压缩贴图有效范围"),
        layout: None,
        vertex: gpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[], compilation_options: default() },
        fragment: Some(gpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: default(),
            targets: &[Some(gpu::TextureFormat::Rgba8UnormSrgb.into())],
        }),
        primitive: default(),
        depth_stencil: None,
        multisample: default(),
        multiview_mask: None,
        cache: None,
    })
}
fn upload(
    mut data: ResMut<ExtractedAssets<GpuImage>>,
    mut assets: ResMut<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    sampler: Res<DefaultImageSampler>,
    mut pipeline_cache: Local<Option<CachedPipeline>>,
) {
    data.extracted.retain(|(id, image)| {
        let d = &image.texture_descriptor;
        let (w, h) = (d.size.width, d.size.height);
        // 界面图集按 6×6 重新编码后宽高不再是块倍数，同样逐级读回有效范围。BC7 的块与 ASTC 4×4 一样是 16 字节。
        let block = match d.format {
            gpu::TextureFormat::Astc { block: gpu::AstcBlock::B4x4, channel: gpu::AstcChannel::UnormSrgb } => 4,
            gpu::TextureFormat::Astc { block: gpu::AstcBlock::B6x6, channel: gpu::AstcChannel::UnormSrgb } => 6,
            gpu::TextureFormat::Bc7RgbaUnormSrgb => 4,
            _ => return true,
        };
        if w % block == 0 && h % block == 0 {
            return true;
        }
        assert_eq!(d.size.depth_or_array_layers, 1, "非整块压缩贴图仅支持本批二维图集");
        assert_eq!(d.mip_level_count, w.max(h).ilog2() + 1, "原尺寸压缩贴图缺少 mip");
        let bytes = image.data.as_ref().expect("原尺寸压缩贴图缺少数据");
        let gpu = device.wgpu_device();
        #[cfg(all(target_family = "wasm", target_feature = "atomics"))]
        let pipe = pipeline_cache.get_or_insert_with(|| send_wrapper::SendWrapper::new(pipeline(gpu)));
        #[cfg(not(all(target_family = "wasm", target_feature = "atomics")))]
        let pipe = pipeline_cache.get_or_insert_with(|| pipeline(gpu));
        let layout = pipe.get_bind_group_layout(0);
        let mut desc = d.clone();
        desc.format = gpu::TextureFormat::Rgba8UnormSrgb;
        desc.usage |= gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC;
        desc.view_formats = &[];
        let result = device.create_texture(&desc);
        let mut offset = 0;
        let mut encoder = gpu.create_command_encoder(&default());
        for i in 0..d.mip_level_count {
            let (x, y) = ((w >> i).max(1), (h >> i).max(1));
            let (a, b) = (x.next_multiple_of(block), y.next_multiple_of(block));
            let end = offset + (a / block * b / block * 16) as usize;
            let src = device.create_texture_with_data(
                &queue,
                &gpu::TextureDescriptor {
                    label: Some("原始压缩块"),
                    size: gpu::Extent3d { width: a, height: b, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: gpu::TextureDimension::D2,
                    format: d.format,
                    usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                gpu::util::TextureDataOrder::MipMajor,
                &bytes[offset..end],
            );
            offset = end;
            let source_view = src.create_view(&default());
            let target_view = result.create_view(&gpu::TextureViewDescriptor { base_mip_level: i, mip_level_count: Some(1), ..default() });
            let group = gpu.create_bind_group(&gpu::BindGroupDescriptor {
                label: None,
                layout: &layout,
                entries: &[gpu::BindGroupEntry { binding: 0, resource: gpu::BindingResource::TextureView(&source_view) }],
            });
            let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                label: Some("保留原尺寸及 sRGB"),
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: gpu::Operations { load: gpu::LoadOp::Clear(gpu::Color::TRANSPARENT), store: gpu::StoreOp::Store },
                })],
                ..default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        assert_eq!(offset, bytes.len(), "原尺寸压缩贴图数据长度不一致");
        queue.submit([encoder.finish()]);
        let texture_view = result.create_view(image.texture_view_descriptor.as_ref().unwrap_or(&default()));
        let sampler = match &image.sampler {
            ImageSampler::Default => (**sampler).clone(),
            ImageSampler::Descriptor(s) => device.create_sampler(&s.as_wgpu()),
        };
        assets.insert(
            *id,
            GpuImage { texture: result, texture_view, sampler, texture_descriptor: desc, texture_view_descriptor: image.texture_view_descriptor.clone(), had_data: true },
        );
        info!("原尺寸 {:?} 已绑定 {w}x{h}，{} 级，共 {offset} 字节", d.format, d.mip_level_count);
        false
    });
}
