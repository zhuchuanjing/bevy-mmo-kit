use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat},
    shader::ShaderRef,
};
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
#[bind_group_data(PlantKey)]
pub struct Grass {
    #[texture(0)]
    #[sampler(1)]
    diffuse: Handle<Image>,
    #[texture(2)]
    #[sampler(3)]
    light: Handle<Image>,
    #[uniform(4)]
    params: Vec4,
    #[uniform(5)]
    ground: Vec4,
    #[texture(8)]
    coverage: Option<Handle<Image>>,
    exact_coverage: bool,
    billboard: bool,
    #[cfg(feature = "ground-weather")]
    #[uniform(11)]
    pub(crate) snow: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(12)]
    #[sampler(13)]
    pub(crate) snow_mask: Option<Handle<Image>>,
}

impl Grass {
    pub fn patch(diffuse: Handle<Image>, light: Handle<Image>, min: Vec2, size: Vec2, wind: [f32; 3], shape: Shape) -> Self {
        Self {
            diffuse,
            light,
            params: Vec4::new(0.38, wind[0], wind[1], wind[2]),
            ground: Vec4::new(min.x, -min.y, size.x, size.y),
            coverage: None,
            exact_coverage: false,
            billboard: shape == Shape::Billboard,
            #[cfg(feature = "ground-weather")]
            snow: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow_mask: None,
        }
    }
    pub fn with_coverage(mut self, coverage: Handle<Image>) -> Self {
        self.coverage = Some(coverage);
        self.exact_coverage = true;
        self
    }

    pub fn crown(diffuse: Handle<Image>, light: Handle<Image>, coverage: Option<Handle<Image>>, lighting: f32, cutoff: f32) -> Self {
        Self {
            diffuse, light, coverage, params: Vec4::new(cutoff, 0., 0., lighting), ground: Vec4::ZERO, exact_coverage: false, billboard: false,
            #[cfg(feature = "ground-weather")]
            snow: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow_mask: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlantKey {
    exact_coverage: bool,
    billboard: bool,
    crown: bool,
    coverage: bool,
}

impl From<&Grass> for PlantKey {
    fn from(grass: &Grass) -> Self {
        Self { exact_coverage: grass.exact_coverage, billboard: grass.billboard, crown: grass.params.w < 0., coverage: grass.coverage.is_some() }
    }
}

impl Material for Grass {
    fn vertex_shader() -> ShaderRef {
        crate::shaders::paths().grass.into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        crate::shaders::paths().grass.into()
    }
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().surface.into()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        crate::shaders::paths().shadow.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(self.params.x)
    }
    fn specialize(
        _: &MaterialPipeline,
        desc: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        desc.primitive.cull_mode = None;
        if key.bind_group_data.crown {
            desc.vertex.shader_defs.push("TREE_CROWN".into());
        }
        if let Some(fragment) = desc.fragment.as_mut() {
            fragment.shader_defs.push("FOLIAGE".into());
            #[cfg(feature = "ground-weather")]
            fragment.shader_defs.push("SCENERY_SNOW".into());
            if key.bind_group_data.coverage {
                fragment.shader_defs.push("LEAF_COVERAGE".into());
                // 树冠沿用 ASTC 解码透明度的预通道缓存，草簇则以原始遮罩为准。
                if key.bind_group_data.exact_coverage {
                    fragment.shader_defs.push("GRASS_COVERAGE".into());
                }
            }
        }
        if key.bind_group_data.billboard {
            desc.vertex.shader_defs.push("GRASS_BILLBOARD".into());
        }
        Ok(())
    }
}

/// 原始透明度按 mip 级紧密存放。复用颜色图的采样器，保留非方形贴图的尾级。
pub fn coverage_image(name: &str, diffuse: &Image, alpha: Vec<u8>) -> Result<Image, String> {
    let desc = &diffuse.texture_descriptor;
    let size = desc.size;
    let count = desc.mip_level_count;
    if desc.dimension != TextureDimension::D2
        || size.depth_or_array_layers != 1
        || size.width == 0
        || size.height == 0
        || count != size.width.max(size.height).ilog2() + 1
        || !matches!(desc.format, TextureFormat::Astc { .. } | TextureFormat::Bc7RgbaUnormSrgb)
    {
        return Err(format!("草簇 {name} 需要单层完整 ASTC 或 BC7 mip 链，实际 {:?} {:?} {count} 级", size, desc.format));
    }
    let expected: u64 = (0..count).map(|m| u64::from((size.width >> m).max(1)) * u64::from((size.height >> m).max(1))).sum();
    if alpha.len() as u64 != expected {
        return Err(format!("草簇 {name} 的 R8 遮罩 {count} 级需 {expected} 字节，实际 {}", alpha.len()));
    }
    let mut image = Image::new_uninit(size, TextureDimension::D2, TextureFormat::R8Unorm, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = count;
    image.sampler = diffuse.sampler.clone();
    image.data = Some(alpha);
    Ok(image)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Billboard,
    Cross,
    Tuft,
}

/// 每簇沿用场景位置、半宽方向、高度和颜色。高度查询接收 Bevy 世界坐标。
pub fn mesh(stems: impl ExactSizeIterator<Item = [f32; 9]>, min: Vec2, size: Vec2, shape: Shape, elevation: impl Fn(Vec3) -> f32) -> Mesh {
    let count = stems.len();
    let billboard = shape == Shape::Billboard;
    let tuft = shape == Shape::Tuft;
    let n = count
        * if billboard {
            4
        } else if tuft {
            12
        } else {
            8
        };
    let mut pos = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);
    let mut uv = Vec::with_capacity(n);
    let mut roots = Vec::with_capacity(n);
    let mut colors = Vec::with_capacity(n);
    let mut indices = Vec::with_capacity(count * if tuft { 24 } else { 12 });
    for [x, y, z, dx, dz, h, r, g, b] in stems {
        let stem = Vec3::new(x, y, z);
        let root = (Vec2::new(x, -z) - min) / size;
        let root = [root.x, 1. - root.y];
        if billboard {
            let i = pos.len() as u32;
            let width = dx.hypot(dz);
            // 对角线覆盖旋转后的范围。顶点着色阶段使用原宽度面向相机。
            let d = Vec3::new(width, 0., width);
            let top = stem + Vec3::Y * h;
            let normal = Vec3::new(elevation(stem - Vec3::X * 0.15) - elevation(stem + Vec3::X * 0.15), 0.3, elevation(stem - Vec3::Z * 0.15) - elevation(stem + Vec3::Z * 0.15))
                .normalize();
            pos.extend([stem - d, stem + d, top + d, top - d].map(|p| p.to_array()));
            normals.extend([normal.to_array(); 4]);
            uv.extend([[0., 1.], [1., 1.], [1., 0.], [0., 0.]]);
            roots.extend([root; 4]);
            colors.extend([[r, g, b, 1.]; 4]);
            indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
            continue;
        }
        for dir in [Vec3::new(dx, 0., dz), Vec3::new(-dz, 0., dx)] {
            let i = pos.len() as u32;
            let foot = |offset: Vec3| {
                let mut p = stem + offset;
                p.y = elevation(p).min(y + h * 0.6) - 0.075;
                p
            };
            let top = stem + Vec3::Y * h;
            let width = if tuft { 0.72 } else { 1. };
            let left = foot(-dir * width);
            let right = foot(dir * width);
            let base = dir.normalize_or_zero();
            let slope = ((left.y - right.y) / (2. * dir.length()).max(0.01)).clamp(-1., 1.);
            let up = Vec3::Y + base * (slope * 0.48);
            let spread = base * 0.46;
            if tuft {
                // 在腰部增加一段，根部收束，两个叶扇各自外展。每簇沿用原密度格和方位。
                let across = Vec3::new(-base.z, 0., base.x);
                let arc = across * h * 0.18;
                for (row, (t, width)) in [(0., 0.72), (0.50, 0.96), (1., 1.04)].into_iter().enumerate() {
                    for sign in [-1., 1.] {
                        let edge = dir * (sign * width);
                        let p = if row == 0 { if sign < 0. { left } else { right } } else { stem + edge + Vec3::Y * (h * t) + arc * (t * t) };
                        pos.push(p.to_array());
                        normals.push((up.lerp(Vec3::Y, t) + spread * sign + across * (t * 0.36)).normalize().to_array());
                        uv.push([0.5 + sign * 0.5, 1. - t]);
                        roots.push(root);
                        // 顶点色的透明通道只用于区分草扇和花卉，裁切仍以成品贴图为准。
                        colors.push([r, g, b, 0.]);
                    }
                }
                indices.extend([i, i + 1, i + 3, i, i + 3, i + 2, i + 2, i + 3, i + 5, i + 2, i + 5, i + 4]);
                continue;
            }
            normals.extend([up - spread, up + spread, Vec3::Y + spread, Vec3::Y - spread].map(|v| v.normalize().to_array()));
            pos.extend([left, right, top + dir, top - dir].map(|p| p.to_array()));
            uv.extend([[0., 1.], [1., 1.], [1., 0.], [0., 0.]]);
            roots.extend([root; 4]);
            colors.extend([[r, g, b, 1.]; 4]);
            indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, roots)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::{AstcBlock, AstcChannel, Extent3d};

    #[test]
    fn rectangular_coverage_keeps_last_mip() {
        let size = Extent3d { width: 256, height: 128, depth_or_array_layers: 1 };
        let format = TextureFormat::Astc { block: AstcBlock::B4x4, channel: AstcChannel::UnormSrgb };
        let mut diffuse = Image::new_uninit(size, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
        diffuse.texture_descriptor.mip_level_count = 9;
        let bytes: Vec<u8> = (0..43691).map(|v| v as u8).collect();
        let mask = coverage_image("形状", &diffuse, bytes.clone()).unwrap();
        assert_eq!(mask.texture_descriptor.mip_level_count, 9);
        assert_eq!(mask.texture_descriptor.format, TextureFormat::R8Unorm);
        assert_eq!(mask.data.unwrap(), bytes);
        assert!(coverage_image("少尾级", &diffuse, vec![0; 43690]).is_err());
        diffuse.texture_descriptor.mip_level_count = 8;
        assert!(coverage_image("缺颜色尾级", &diffuse, vec![0; 43690]).is_err());
    }

    #[test]
    fn original_mask_and_cached_alpha_are_distinct() {
        let cached = Grass::crown(default(), default(), Some(default()), -1., 0.63432837);
        let key = PlantKey::from(&cached);
        assert!(key.coverage && key.crown && !key.exact_coverage);
        let crown = cached.with_coverage(default());
        assert!(PlantKey::from(&crown).exact_coverage);
        assert!(matches!(crown.alpha_mode(), AlphaMode::Mask(v) if v == 0.63432837));
        let patch = Grass::patch(default(), default(), Vec2::ZERO, Vec2::ONE, [0.1; 3], Shape::Cross);
        assert!(!PlantKey::from(&patch).coverage);
        let key = PlantKey::from(&patch.with_coverage(default()));
        assert!(key.exact_coverage && key.coverage && !key.crown);
    }
}
