//! 接收游戏侧已验收的 ASTC 成品或第二套 BC7 成品，或已校验的线性数据，不在运行时重采样。
use bevy::{
    asset::RenderAssetUsages,
    image::{CompressedImageFormats, ImageAddressMode, ImageSampler, ImageSamplerDescriptor, ktx2_buffer_to_image},
    prelude::*,
    render::render_resource::{Extent3d, TextureDataOrder, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension},
};

pub fn astc(name: &str, bytes: &[u8], layers: u32, anisotropy: u16) -> Result<Image, String> {
    let formats = CompressedImageFormats::ASTC_LDR | CompressedImageFormats::BC;
    let mut image = ktx2_buffer_to_image(bytes, formats, true).map_err(|e| format!("贴图 {name} 解码错误 {e}"))?;
    let desc = &image.texture_descriptor;
    let compressed = matches!(desc.format, TextureFormat::Astc { .. } | TextureFormat::Bc7RgbaUnormSrgb);
    if desc.size.depth_or_array_layers != layers || desc.dimension != TextureDimension::D2 || !compressed {
        return Err(format!("贴图 {name} 需要 {layers} 层二维 ASTC 或 BC7，实际 {:?} {:?} {:?}", desc.dimension, desc.size, desc.format));
    }
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        anisotropy_clamp: anisotropy,
        ..ImageSamplerDescriptor::linear()
    });
    Ok(image)
}

/// 按原始 mip 顺序拆成两个非空二维数组。拆分完成后再处理各自的图形后端兼容层。
pub fn split_mip_array(name: &str, mut image: Image, first: u32) -> Result<(Image, Image), String> {
    let desc = &image.texture_descriptor;
    let layers = desc.size.depth_or_array_layers;
    if desc.dimension != TextureDimension::D2 || desc.sample_count != 1 || image.data_order != TextureDataOrder::MipMajor
        || first == 0 || first >= layers || desc.mip_level_count == 0
    {
        return Err(format!("贴图 {name} 需要按 mip 存放的二维数组，实际 {:?} {:?}，分界 {first}", desc.size, image.data_order));
    }
    let bytes = image.data.take().ok_or_else(|| format!("贴图 {name} 缺少数组数据"))?;
    let (bw, bh) = desc.format.block_dimensions();
    let block = desc.format.block_copy_size(None).ok_or_else(|| format!("贴图 {name} 无法计算块大小"))?;
    let capacity = bytes.len() / layers as usize * first as usize;
    let mut left = Vec::with_capacity(capacity);
    let mut right = Vec::with_capacity(bytes.len() - capacity);
    let mut remaining = bytes.as_slice();
    for mip in 0..desc.mip_level_count {
        let size = desc.size.mip_level_size(mip, desc.dimension);
        let length = [size.width.div_ceil(bw), size.height.div_ceil(bh), block, layers]
            .into_iter().try_fold(1usize, |n, d| n.checked_mul(d as usize))
            .ok_or_else(|| format!("贴图 {name} 第 {mip} 级长度溢出"))?;
        let level = remaining.split_off(..length).ok_or_else(|| format!("贴图 {name} 第 {mip} 级需要 {length} 字节，剩余 {}", remaining.len()))?;
        let (a, b) = level.split_at(length / layers as usize * first as usize);
        left.extend_from_slice(a);
        right.extend_from_slice(b);
    }
    if !remaining.is_empty() {
        return Err(format!("贴图 {name} 数组末尾多出 {} 字节", remaining.len()));
    }
    let mut a = image.clone();
    for (part, count, data) in [(&mut a, first, left), (&mut image, layers - first, right)] {
        part.texture_descriptor.size.depth_or_array_layers = count;
        part.data = Some(data);
        let view = part.texture_view_descriptor.get_or_insert_default();
        view.dimension = Some(TextureViewDimension::D2Array);
        view.base_array_layer = 0;
        view.array_layer_count = Some(count);
    }
    Ok((a, image))
}

/// 单层权重图或颜色图仍绑定为二维数组。WebGL2 依靠物理层数选择纹理目标。
pub fn single_layer_array(name: &str, mut image: Image, webgl2: bool) -> Result<Image, String> {
    let desc = &mut image.texture_descriptor;
    if desc.dimension != TextureDimension::D2 || desc.size.depth_or_array_layers != 1 || desc.sample_count != 1 {
        return Err(format!("贴图 {name} 需要单层二维图，实际 {:?} {:?}", desc.dimension, desc.size));
    }
    let bytes = image.data.as_mut().filter(|b| !b.is_empty()).ok_or_else(|| format!("贴图 {name} 缺少单层数据"))?;
    if webgl2 {
        bytes.resize(bytes.len() * 2, 0);
        image.data_order = TextureDataOrder::LayerMajor;
        desc.size.depth_or_array_layers = 2;
    }
    let view = image.texture_view_descriptor.get_or_insert_default();
    view.dimension = Some(TextureViewDimension::D2Array);
    view.base_array_layer = 0;
    view.array_layer_count = Some(1);
    Ok(image)
}

/// WebGL2 会按物理尺寸猜测纹理目标。避免将方形的 6 层倍数二维数组误分配为立方纹理。
pub fn prepare_webgl_2d_array(name: &str, image: &mut Image) -> Result<(), String> {
    let desc = &image.texture_descriptor;
    let Some(view) = image.texture_view_descriptor.as_mut() else { return Ok(()) };
    let size = desc.size;
    let layers = size.depth_or_array_layers;
    if view.dimension != Some(TextureViewDimension::D2Array)
        || desc.dimension != TextureDimension::D2
        || size.width != size.height
        || desc.sample_count != 1
        || layers < 6
        || !layers.is_multiple_of(6)
    {
        return Ok(());
    }
    let (block_width, block_height) = desc.format.block_dimensions();
    let block_bytes = desc.format.block_copy_size(None).ok_or_else(|| format!("贴图 {name} 无法计算数据块字节数"))?;
    let data = image.data.as_ref().ok_or_else(|| format!("贴图 {name} 缺少二维数组数据"))?;
    if image.data_order != TextureDataOrder::MipMajor {
        return Err(format!("贴图 {name} 的纹理数组需要按 mip 存放"));
    }
    let mut offset = 0;
    let mut padded = Vec::with_capacity(data.len() + data.len() / layers as usize);
    for mip in 0..desc.mip_level_count {
        let level = size.mip_level_size(mip, desc.dimension);
        let layer_bytes = (level.width.div_ceil(block_width) * level.height.div_ceil(block_height) * block_bytes) as usize;
        let end = offset + layer_bytes * layers as usize;
        let pixels = data.get(offset..end).ok_or_else(|| format!("贴图 {name} 第 {mip} 级数组数据不完整"))?;
        padded.extend_from_slice(pixels);
        padded.extend_from_slice(&pixels[pixels.len() - layer_bytes..]);
        offset = end;
    }
    if offset != data.len() {
        return Err(format!("贴图 {name} 数组数据长度不符，读取 {offset} 字节，实际 {} 字节", data.len()));
    }
    // 只在物理末尾追加一层，材质仍通过原层数和顺序访问贴图。
    image.texture_descriptor.size.depth_or_array_layers += 1;
    if view.array_layer_count.is_none() {
        view.array_layer_count = Some(layers - view.base_array_layer);
    }
    image.data = Some(padded);
    Ok(())
}

/// 逐层连续的原始 RGBA 字节，保留第四通道。权重和烘焙光照均使用线性采样。
pub fn linear_rgba(name: &str, data: Vec<u8>, width: u32, height: u32, layers: u32) -> Result<Image, String> {
    let size = Extent3d { width, height, depth_or_array_layers: layers };
    let len = [width, height, layers].into_iter().try_fold(4usize, |n, d| n.checked_mul(d as usize));
    if data.is_empty() || len != Some(data.len()) {
        return Err(format!("数据图 {name} 尺寸 {width}×{height}×{layers} 与 {} 字节不符", data.len()));
    }
    let mut image = Image::new(size, TextureDimension::D2, data, TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    Ok(image)
}

/// PNG 字节解码成带 mip 链的 sRGB 贴图，高度必须是层数的整数倍。
pub fn png_mip(images: &mut Assets<Image>, name: &str, bytes: &[u8], layers: u32, anisotropy: u16, cutoff: Option<f32>) -> Handle<Image> {
    let raw = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("贴图 {name} 解码错误 {e}"))
        .into_rgba8();
    assert!(layers != 0 && raw.height().is_multiple_of(layers), "贴图 {name} 高度与 {layers} 层不符");
    mip_texture(images, raw, layers, TextureFormat::Rgba8UnormSrgb, anisotropy, cutoff.map(|alpha| (alpha * 255.).ceil() as u8))
}

// 每级 mip 在原图的透明裁切阈值下保持叶片覆盖率，避免树冠和草叶远景消失。
fn preserve_coverage(level: &mut image::RgbaImage, cutoff: u8, coverage: f32) {
    if level.width().min(level.height()) < 4 || coverage <= 0. || coverage >= 1. {
        return;
    }
    let mut histogram = [0u32; 256];
    for pixel in level.pixels() {
        histogram[pixel[3] as usize] += 1;
    }
    let expected = (coverage * (level.width() * level.height()) as f32).round() as u32;
    let mut total = 0u32;
    let mut best = (u32::MAX, cutoff);
    for threshold in (1..=255u8).rev() {
        total += histogram[threshold as usize];
        let diff = total.abs_diff(expected);
        if diff < best.0 || (diff == best.0 && threshold.abs_diff(cutoff) < best.1.abs_diff(cutoff)) {
            best = (diff, threshold);
        }
    }
    let gain = (cutoff as f32 / best.1 as f32).clamp(0.78, 1.6);
    if gain != 1. {
        for pixel in level.pixels_mut() {
            pixel[3] = (pixel[3] as f32 * gain).round() as u8;
        }
    }
}

pub fn mip_texture(images: &mut Assets<Image>, raw: image::RgbaImage, layers: u32, format: TextureFormat, anisotropy: u16, cutoff: Option<u8>) -> Handle<Image> {
    let (w, h) = (raw.width(), raw.height() / layers);
    let mut image = Image::new_uninit(Extent3d { width: w, height: h, depth_or_array_layers: layers }, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    let mut pixels = Vec::new();
    for row in 0..layers {
        let mut part = image::imageops::crop_imm(&raw, 0, row * h, w, h).to_image();
        let coverage = cutoff.map(|c| part.pixels().filter(|p| p[3] >= c).count() as f32 / (w * h) as f32);
        loop {
            if let (Some(c), Some(target)) = (cutoff, coverage)
                && part.width() < w
            {
                // 只修改要上传的数据，不让校正逐层累积。
                let mut corrected = part.clone();
                preserve_coverage(&mut corrected, c, target);
                pixels.extend_from_slice(&corrected);
            } else {
                pixels.extend_from_slice(&part);
            }
            if part.width() == 1 && part.height() == 1 {
                break;
            }
            part = image::imageops::resize(&part, (part.width() / 2).max(1), (part.height() / 2).max(1), image::imageops::FilterType::Triangle);
        }
    }
    image.data = Some(pixels);
    image.texture_descriptor.mip_level_count = 1 + w.max(h).ilog2();
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        anisotropy_clamp: anisotropy,
        ..ImageSamplerDescriptor::linear()
    });
    if layers > 1 {
        image.texture_view_descriptor =
            Some(TextureViewDescriptor { dimension: Some(if layers == 6 { TextureViewDimension::Cube } else { TextureViewDimension::D2Array }), ..default() });
    }
    images.add(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_preserves_each_compressed_mip() {
        use wgpu::{AstcBlock, AstcChannel};
        for format in [TextureFormat::Bc7RgbaUnormSrgb, TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb }] {
            let mut image = Image::new_uninit(Extent3d { width: 8, height: 4, depth_or_array_layers: 6 },
                TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
            image.data_order = TextureDataOrder::MipMajor;
            image.texture_descriptor.mip_level_count = 4;
            let mut data = Vec::new();
            for level in 0..4 {
                for layer in 0..6 {
                    data.extend(std::iter::repeat_n(10 * level + layer, if level == 0 { 32 } else { 16 }));
                }
            }
            image.data = Some(data);
            assert!(split_mip_array("图", image.clone(), 6).is_err());
            let (a, b) = split_mip_array("图", image.clone(), 3).unwrap();
            for (i, part) in [a, b].iter().enumerate() {
                assert_eq!(part.texture_descriptor.size.depth_or_array_layers, 3);
                assert_eq!(part.texture_view_descriptor.as_ref().unwrap().array_layer_count, Some(3));
                let bytes = part.data.as_ref().unwrap();
                assert_eq!(bytes.len(), 240);
                for (mip, offset) in [0, 96, 144, 192].into_iter().enumerate() {
                    for layer in 0..3 {
                        let n = if mip == 0 { 32 } else { 16 };
                        let start = offset + layer * n;
                        assert!(bytes[start..start+n].iter().all(|&v| v as usize == 10*mip + i*3 + layer));
                    }
                }
            }
            image.data.as_mut().unwrap().pop();
            assert!(split_mip_array("图", image, 3).is_err());
        }
    }

    #[test]
    fn single_layer_keeps_logical_size_and_original_bytes() {
        for gl in [false, true] {
            let image = linear_rgba("权重", vec![7; 16], 2, 2, 1).unwrap();
            let result = single_layer_array("权重", image, gl).unwrap();
            assert_eq!(result.texture_descriptor.size.depth_or_array_layers, if gl { 2 } else { 1 });
            assert_eq!(result.texture_view_descriptor.unwrap().array_layer_count, Some(1));
            let data = result.data.unwrap();
            assert_eq!(data[..16], [7; 16]);
            assert_eq!(data[16..], vec![0; if gl { 16 } else { 0 }]);
        }
    }

    #[test]
    fn keep_all_linear_channels() {
        let source: Vec<_> = (0..=255).cycle().take(3 * 256).collect();
        let image = linear_rgba("权重", source.clone(), 8, 8, 3).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(image.data.unwrap(), source);
        assert!(linear_rgba("权重", source, 8, 8, 2).is_err());
        assert!(linear_rgba("光照", Vec::new(), 0, 0, 0).is_err());
    }

    #[test]
    fn png_mip_builds_a_mip_chain() {
        let raw = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(raw).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let mut images = Assets::<Image>::default();
        let handle = png_mip(&mut images, "测试", &bytes.into_inner(), 1, 1, None);
        let image = images.get(&handle).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        assert_eq!(image.texture_descriptor.size, Extent3d { width: 4, height: 4, depth_or_array_layers: 1 });
        assert!(image.texture_descriptor.mip_level_count > 1);
    }

    #[test]
    fn cutout_coverage_keeps_thin_leaves() {
        // 缩小时原先 1/4 的叶片只余 85 的透明度，普通阈值裁切会把它们全部剔除。
        let mut level = image::RgbaImage::from_fn(8, 8, |x, _| image::Rgba([41, 80, 23, if x < 2 { 85 } else { 0 }]));
        preserve_coverage(&mut level, 97, 0.25);
        assert_eq!(level.pixels().filter(|p| p[3] >= 97).count(), 16);
        assert!(level.pixels().all(|p| p.0[..3] == [41, 80, 23]));
    }
}
