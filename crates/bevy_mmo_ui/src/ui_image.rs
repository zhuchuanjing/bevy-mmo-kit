//! UI 图集使用 ASTC 或 BC7 颜色和独立的原像素透明度。切片一律使用左上角起算的原图坐标。
use bevy::{
    asset::RenderAssetUsages,
    image::{CompressedImageFormats, ImageSampler, ktx2_buffer_to_image},
    prelude::*,
    reflect::TypePath,
    render::render_resource::{AsBindGroup, AstcBlock, AstcChannel, Extent3d, RenderPipelineDescriptor, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct UiImageMaterial {
    #[texture(0)]
    #[sampler(1)]
    color: Handle<Image>,
    #[texture(2)]
    coverage: Handle<Image>,
    #[uniform(3)]
    bounds: Vec4,
    #[uniform(4)]
    tint: LinearRgba,
}

impl UiMaterial for UiImageMaterial {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().ui_image.into()
    }

    fn specialize(descriptor: &mut RenderPipelineDescriptor, _: UiMaterialKey<Self>) {
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader_defs.push("UI_IMAGE_TINT".into());
        }
    }
}

#[derive(Clone)]
pub struct UiTexture {
    pub size: UVec2,
    color: Handle<Image>,
    coverage: Handle<Image>,
}

impl UiTexture {
    /// 颜色图只接受单层、单级的 4×4 ASTC sRGB（裸 ASTC 头或 KTX2）与 BC7 sRGB（KTX2），透明度是无头 R8。
    pub fn load(images: &mut Assets<Image>, name: &str, size: UVec2, color: &[u8], alpha: Vec<u8>) -> Result<Self, String> {
        let (color, coverage) = decode(name, size, color, alpha)?;
        Ok(Self { size, color: images.add(color), coverage: images.add(coverage) })
    }

    /// 右下边界不包含在内。一个图集可由多片共用，节点布局由游戏侧决定。
    pub fn material(&self, region: Option<URect>) -> Result<UiImageMaterial, String> {
        self.material_tinted(region, 0xffffffff)
    }

    /// 原版 SetFaceColor 的 0xAARRGGBB。RGB 按 sRGB 解码，透明度独立乘原始 R8。
    pub fn material_tinted(&self, region: Option<URect>, argb: u32) -> Result<UiImageMaterial, String> {
        let rect = region.unwrap_or(URect { min: UVec2::ZERO, max: self.size });
        if !rect.min.cmplt(rect.max).all() || !rect.max.cmple(self.size).all() {
            return Err(format!("界面切片 {rect:?} 为空或超出原图 {:?}", self.size));
        }
        let [a, r, g, b] = argb.to_be_bytes();
        Ok(UiImageMaterial {
            color: self.color.clone(),
            coverage: self.coverage.clone(),
            bounds: vec4(rect.min.x as f32, rect.min.y as f32, rect.max.x as f32, rect.max.y as f32),
            tint: Srgba::rgba_u8(r, g, b, a).into(),
        })
    }
}

/// 九宫切片在一条轴上的分界。角宽为零或两侧角宽之和达到原图边长时退化成整条；
/// 目标长度比两倍角宽还短时角宽按目标长度折半，避免拉伸后两侧的角重叠。
pub fn slice_stops(source: u32, len: f32, corner: u32) -> Vec<f32> {
    if corner == 0 || corner * 2 >= source {
        return vec![0., len];
    }
    let c = (corner as f32).min(len * 0.5);
    vec![0., c, len - c, len]
}

/// 颜色图的容器：裸 ASTC 头，或 KTX2。
const KTX2: [u8; 12] = [0xab, 0x4b, 0x54, 0x58, 0x20, 0x32, 0x30, 0xbb, 0x0d, 0x0a, 0x1a, 0x0a];

/// 裸 ASTC：标准 16 字节头，格式与尺寸由头给出。
fn astc_color(name: &str, size: UVec2, astc: &[u8]) -> Result<(TextureFormat, Vec<u8>), String> {
    let Some((header, blocks)) = astc.split_at_checked(16) else {
        return Err(format!("界面图 {name} 的 ASTC 头不完整"));
    };
    if header[..7] != [0x13, 0xab, 0xa1, 0x5c, 4, 4, 1] || header[13..] != [1, 0, 0] {
        return Err(format!("界面图 {name} 需要单层二维 ASTC 4×4"));
    }
    let read24 = |i: usize| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], 0]);
    if size.min_element() == 0 || size != uvec2(read24(7), read24(10)) {
        return Err(format!("界面图 {name} 原尺寸 {size:?} 无效或与 ASTC 头不符"));
    }
    Ok((TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb }, blocks.to_vec()))
}

/// KTX2：单层、单级的 ASTC 4×4 sRGB 或 BC7 sRGB。尺寸以调用方给出的原尺寸为准。
fn ktx2_color(name: &str, size: UVec2, ktx2: &[u8]) -> Result<(TextureFormat, Vec<u8>), String> {
    let mut image = ktx2_buffer_to_image(ktx2, CompressedImageFormats::ASTC_LDR | CompressedImageFormats::BC, true)
        .map_err(|e| format!("界面图 {name} 的 KTX2 解码错误 {e}"))?;
    let desc = &image.texture_descriptor;
    let format = desc.format;
    let (width, height) = (desc.size.width, desc.size.height);
    if desc.dimension != TextureDimension::D2 || desc.size.depth_or_array_layers != 1 || desc.mip_level_count != 1 {
        return Err(format!("界面图 {name} 需要单层、单级的二维 KTX2"));
    }
    if !matches!(format, TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb } | TextureFormat::Bc7RgbaUnormSrgb) {
        return Err(format!("界面图 {name} 需要 ASTC 4×4 sRGB 或 BC7 sRGB，实际 {format:?}"));
    }
    if size.min_element() == 0 || (width, height) != (size.x, size.y) {
        return Err(format!("界面图 {name} 原尺寸 {size:?} 无效或与 KTX2 头不符"));
    }
    let data = image.data.take().ok_or_else(|| format!("界面图 {name} 的 KTX2 缺少数据"))?;
    Ok((format, data))
}

/// 颜色图按容器取格式与块数据，两张图都按有效范围建。4×4 的每个块占 16 字节。
pub fn decode(name: &str, size: UVec2, color: &[u8], alpha: Vec<u8>) -> Result<(Image, Image), String> {
    let (format, blocks) = if color.starts_with(&KTX2) { ktx2_color(name, size, color)? } else { astc_color(name, size, color)? };
    // 用 u64 比较，避免 wasm32 的尺寸乘积截断。
    let width = size.x.next_multiple_of(4);
    let height = size.y.next_multiple_of(4);
    if blocks.len() as u64 != u64::from(width) * u64::from(height) || alpha.len() as u64 != u64::from(size.x) * u64::from(size.y) {
        return Err(format!("界面图 {name} 尺寸 {size:?} 与颜色 {} 字节或透明度 {} 字节不符", blocks.len(), alpha.len()));
    }
    let make = |width, height, bytes, format| {
        let mut image = Image::new(Extent3d { width, height, depth_or_array_layers: 1 }, TextureDimension::D2, bytes, format, RenderAssetUsages::RENDER_WORLD);
        image.sampler = ImageSampler::linear();
        image
    };
    Ok((make(width, height, blocks, format), make(size.x, size.y, alpha, TextureFormat::R8Unorm)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Vec<u8> {
        let mut data = vec![0x13, 0xab, 0xa1, 0x5c, 4, 4, 1, 5, 0, 0, 3, 0, 0, 1, 0, 0];
        data.extend(0..32);
        data
    }

    #[test]
    fn slice_stops_cover_whole_axis_when_corners_are_absent_or_too_wide() {
        assert_eq!(slice_stops(40, 40., 0), [0., 40.]);
        assert_eq!(slice_stops(40, 40., 20), [0., 40.]);
        assert_eq!(slice_stops(40, 40., 21), [0., 40.]);
        assert_eq!(slice_stops(40, 12., 0), [0., 12.]);
    }

    #[test]
    fn slice_stops_keep_source_corners_and_fold_them_into_short_targets() {
        assert_eq!(slice_stops(40, 40., 10), [0., 10., 30., 40.]);
        // 目标比两倍角宽还短：角宽折半，中段消失，由调用方跳过零长度分段。
        assert_eq!(slice_stops(40, 12., 10), [0., 6., 6., 12.]);
        assert_eq!(slice_stops(40, 100., 10), [0., 10., 90., 100.]);
    }

    #[test]
    fn block_padding_keeps_mask_and_slices_in_original_coordinates() {
        let data = source();
        let size = uvec2(5, 3);
        let raw: Vec<_> = (0..15).collect();
        let mut images = Assets::default();
        let pair = UiTexture::load(&mut images, "test", size, &data, raw.clone()).unwrap();
        let full = pair.material(None).unwrap();
        let edge = pair.material(Some(URect::new(4, 2, 5, 3))).unwrap();
        assert_eq!(full.bounds, vec4(0., 0., 5., 3.));
        assert_eq!(edge.bounds, vec4(4., 2., 5., 3.));
        assert_eq!(edge.color, full.color);
        assert_eq!(edge.coverage, full.coverage);
        let color = images.get(&full.color).unwrap();
        let alpha = images.get(&full.coverage).unwrap();
        assert_eq!(color.size(), uvec2(8, 4));
        assert_eq!(color.data.as_deref(), Some(&data[16..]));
        assert_eq!(alpha.size(), size);
        assert_eq!(alpha.texture_descriptor.format, TextureFormat::R8Unorm);
        assert_eq!(alpha.data.as_deref(), Some(raw.as_slice()));
        for r in [URect::new(4, 2, 6, 3), URect::new(0, 0, 1, 4), URect::new(2, 2, 2, 3), URect { min: size, max: UVec2::ZERO }] {
            assert!(pair.material(Some(r)).is_err());
        }
        assert_eq!(images.len(), 2);
    }

    #[test]
    fn argb_respects_srgb_coverage_and_region() {
        let mut images = Assets::default();
        let pair = UiTexture::load(&mut images, "品质边框", uvec2(5, 3), &source(), vec![0; 15]).unwrap();
        let region = Some(URect::new(1, 1, 5, 3));
        let white = pair.material(region).unwrap();
        let blue = pair.material_tinted(region, 0xff1d4cfc).unwrap();
        assert_eq!(white.tint, LinearRgba::WHITE);
        assert_eq!(blue.bounds, white.bounds);
        assert_eq!(blue.color, white.color);
        assert_eq!(blue.coverage, white.coverage);
        assert_eq!(blue.tint, LinearRgba::from(Srgba::rgb_u8(29, 76, 252)));
        assert_eq!(pair.material_tinted(None, 0x001d4cfc).unwrap().tint.alpha, 0.);
        assert_eq!(pair.material_tinted(None, 0x801d4cfc).unwrap().tint.alpha, 128. / 255.);
        assert!(pair.material_tinted(Some(URect::new(1, 1, 6, 3)), 0).is_err());
        assert_eq!(images.len(), 2);
    }

    #[test]
    fn reject_bad_pairs_before_upload() {
        let mut images = Assets::default();
        let mut reject = |size, data: &[u8], n| {
            assert!(UiTexture::load(&mut images, "test", size, data, vec![0; n]).is_err());
        };
        let size = uvec2(5, 3);
        let data = source();
        for i in 0..16 {
            let mut wrong = data.clone();
            wrong[i] ^= 1;
            reject(size, &wrong, 15);
        }
        for len in [0, 15, 16, 47] {
            reject(size, &data[..len], 15);
        }
        reject(size, &[data.as_slice(), &[0]].concat(), 15);
        reject(size, &data, 14);
        reject(size, &data, 16);
        let mut empty = data.clone();
        empty[7] = 0;
        reject(uvec2(0, 3), &empty[..16], 0);
        assert!(images.is_empty());
    }

    // 与 tools/classic_bc.py 的写出格式一致：12 字节标识、13 个 u32 加两个 u64 的头、
    // 44 字节数据格式描述、级别索引与级别数据。级别数据按从最小到最大的顺序排在描述之后。
    fn ktx2(vk: u32, model: u8, width: u32, height: u32, levels: &[Vec<u8>]) -> Vec<u8> {
        let mut dfd = Vec::new();
        dfd.extend(44u32.to_le_bytes());
        dfd.extend(0u32.to_le_bytes());
        dfd.extend(2u16.to_le_bytes());
        dfd.extend(40u16.to_le_bytes());
        dfd.extend([model, 1, 2, 0, 3, 3, 0, 0]);
        dfd.extend([16u8, 0, 0, 0, 0, 0, 0, 0]);
        dfd.extend(0u16.to_le_bytes());
        dfd.extend([127u8, 0]);
        dfd.extend(0u32.to_le_bytes());
        dfd.extend(0u32.to_le_bytes());
        dfd.extend(0xffff_ffffu32.to_le_bytes());
        let start = 80 + 24 * levels.len();
        let pad = (16 - (start + dfd.len()) % 16) % 16;
        dfd.resize(dfd.len() + pad, 0);
        let mut offsets = Vec::new();
        let mut cursor = start + dfd.len();
        for level in levels.iter().rev() {
            offsets.push((cursor as u64, level.len() as u64));
            cursor += level.len();
        }
        offsets.reverse();
        let mut file = KTX2.to_vec();
        for value in [vk, 1, width, height, 0, 0, 1, levels.len() as u32, 0, start as u32, 44, 0, 0] {
            file.extend(value.to_le_bytes());
        }
        file.extend(0u64.to_le_bytes());
        file.extend(0u64.to_le_bytes());
        for (offset, len) in offsets {
            file.extend(offset.to_le_bytes());
            file.extend(len.to_le_bytes());
            file.extend(len.to_le_bytes());
        }
        file.extend(dfd);
        for level in levels.iter().rev() {
            file.extend(level);
        }
        file
    }

    #[test]
    fn ktx2_carries_bc7_and_astc_colour_at_the_original_size() {
        let size = uvec2(8, 4);
        let blocks: Vec<u8> = (0..32).collect();
        let alpha = vec![7u8; 32];
        let (color, coverage) = decode("BC7", size, &ktx2(146, 134, 8, 4, &[blocks.clone()]), alpha.clone()).unwrap();
        assert_eq!(color.texture_descriptor.format, TextureFormat::Bc7RgbaUnormSrgb);
        assert_eq!(color.size(), size);
        assert_eq!(color.data.as_deref(), Some(blocks.as_slice()));
        assert_eq!(coverage.texture_descriptor.format, TextureFormat::R8Unorm);
        assert_eq!(coverage.size(), size);
        assert_eq!(coverage.data.as_deref(), Some(alpha.as_slice()));
        let (color, _) = decode("ASTC", size, &ktx2(158, 162, 8, 4, &[blocks]), alpha).unwrap();
        assert_eq!(color.texture_descriptor.format, TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb });
    }

    #[test]
    fn ktx2_rejects_other_formats_levels_and_sizes() {
        let size = uvec2(8, 4);
        let blocks: Vec<u8> = (0..32).collect();
        let alpha = vec![0u8; 32];
        let reject = |name, vk, model, width, height, levels: &[Vec<u8>], alpha: Vec<u8>| {
            assert!(decode(name, size, &ktx2(vk, model, width, height, levels), alpha).is_err(), "{name} 应被拒绝");
        };
        // BC1 不在允许的格式里。
        reject("BC1", 132, 128, 8, 4, &[blocks.clone()], alpha.clone());
        // 带 mip 的图集不接受。
        reject("两级", 146, 134, 8, 4, &[blocks.clone(), vec![0; 16]], alpha.clone());
        // 头里的尺寸与原尺寸不符。
        reject("尺寸", 146, 134, 16, 4, &[vec![0; 64]], alpha.clone());
        // 块字节数与原尺寸不符。
        reject("字节", 146, 134, 8, 4, &[vec![0; 16]], alpha.clone());
        // 透明度与原尺寸不符。
        reject("透明度", 146, 134, 8, 4, &[blocks], vec![0; 31]);
    }
}
