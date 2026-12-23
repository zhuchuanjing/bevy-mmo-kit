//! 两组原始分辨率的地表数组。图层顺序始终由权重通道决定。
use bevy::{
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
};

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct LayeredTerrain {
    #[texture(0, dimension = "2d_array")]
    #[sampler(1)]
    pub first: Handle<Image>,
    #[texture(2, dimension = "2d_array")]
    #[sampler(3)]
    pub weights: Handle<Image>,
    #[texture(4)]
    pub lightmap: Handle<Image>,
    #[uniform(5)]
    pub layers: [Vec4; 12],
    #[uniform(5)]
    pub player: Vec4,
    #[texture(7, dimension = "2d_array")]
    #[sampler(8)]
    pub micro: Handle<Image>,
    #[texture(9, dimension = "2d_array")]
    pub second: Handle<Image>,
    #[uniform(5)]
    pub offsets: [Vec4; 6],
    /// 湿度、积雪覆盖和雨量。固定环境传零。
    #[cfg(feature = "ground-weather")]
    #[uniform(5)]
    pub weather: Vec4,
    /// 已校验的线性积雪遮罩，天气生效时由环境插件提供。
    #[cfg(feature = "ground-weather")]
    #[texture(12)]
    #[sampler(13)]
    pub snow_mask: Option<Handle<Image>>,
    #[cfg(feature = "ground-weather")]
    #[uniform(5)]
    pub roof_grid: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(14)]
    pub roof: Option<Handle<Image>>,
}

impl Material for LayeredTerrain {
    fn fragment_shader() -> ShaderRef {
        crate::terrain::surface_shader()
    }
    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &bevy::mesh::MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("TERRAIN_GROUPS".into());
            fragment.shader_defs.push("TERRAIN_OFFSETS".into());
            #[cfg(feature = "ground-weather")]
            fragment.shader_defs.push("TERRAIN_WEATHER".into());
        }
        Ok(())
    }
}

/// 按权重通道依次传入铺贴尺寸、是否在第二组、是否石面。组内保持原顺序。
pub fn layers(source: &[(Vec2, bool, bool)], counts: [usize; 2]) -> Result<[Vec4; 12], String> {
    if source.len() > 12 || counts.contains(&0) {
        return Err(format!("地表层数 {} 或数组分组 {counts:?} 无效", source.len()));
    }
    let mut slots = [0; 2];
    let mut output = [Vec4::ZERO; 12];
    for (i, &(tile, second, stone)) in source.iter().enumerate() {
        if !tile.is_finite() || tile.min_element() <= 0. {
            return Err(format!("地表层 {i} 铺贴尺寸 {tile} 无效"));
        }
        let slot = &mut slots[usize::from(second)];
        *slot += 1;
        // 带符号的层号从一开始，零表示不存在，防止对空权重通道取样。
        let index = *slot as f32;
        output[i] = Vec4::new(tile.x, tile.y, if second { -index } else { index }, if stone { 1. } else { 0. });
    }
    if slots != counts {
        return Err(format!("地表分组需 {slots:?} 层，纹理实际 {counts:?} 层"));
    }
    Ok(output)
}

/// 原版按米记录偏移。每个 uniform 向量依次存两层，Z 轴随网格翻转。
pub fn offsets(source: &[Vec2], channels: usize) -> Result<[Vec4; 6], String> {
    if !(1..=12).contains(&channels) || (!source.is_empty() && source.len() != channels) {
        return Err(format!("地表 {channels} 层与 {} 个偏移不匹配", source.len()));
    }
    let mut output = [Vec4::ZERO; 6];
    for (i, offset) in source.iter().enumerate() {
        if !offset.is_finite() {
            return Err(format!("地表层 {i} 铺贴偏移 {offset} 无效"));
        }
        let axis = 2 * (i % 2);
        output[i / 2][axis] = offset.x;
        output[i / 2][axis + 1] = -offset.y;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_weight_maps_keep_both_brick_offsets() {
        let source: Vec<_> = (0..8).map(|i| (Vec2::splat(8.), [1, 4, 5].contains(&i), false)).collect();
        let tiles = layers(&source, [5, 3]).unwrap();
        assert_eq!(tiles.map(|v| v.z), [1., -1., 2., 3., -2., -3., 4., 5., 0., 0., 0., 0.]);
        let mut origin = [Vec2::ZERO; 8];
        origin[4] = Vec2::new(0.5, 11.);
        origin[7] = origin[4];
        let packed = offsets(&origin, 8).unwrap();
        assert_eq!(packed[2], Vec4::new(0.5, -11., 0., 0.));
        assert_eq!(packed[3], Vec4::new(0., 0., 0.5, -11.));
        assert_eq!(offsets(&[], 11).unwrap(), [Vec4::ZERO; 6]);
        assert!(offsets(&origin, 7).is_err());
        origin[1].x = f32::NAN;
        assert!(offsets(&origin, 8).is_err());
    }
    #[test]
    fn separate_sizes_keep_weight_order() {
        let tile = Vec2::new(4., 7.);
        let source: Vec<_> = (0..11).map(|i| (tile, ![0, 2, 7, 10].contains(&i), i == 3)).collect();
        let mapping = layers(&source, [4, 7]).unwrap();
        assert_eq!(mapping.map(|v| v.z), [1., -1., 2., -2., -3., -4., -5., 3., -6., -7., 4., 0.]);
        assert_eq!(mapping[3], Vec4::new(4., 7., -2., 1.));
        assert_eq!(mapping[11], Vec4::ZERO);
        assert!(layers(&source, [7, 4]).is_err());
        assert!(layers(&[(Vec2::ZERO, false, false), (tile, true, false)], [1, 1]).is_err());
    }
}
