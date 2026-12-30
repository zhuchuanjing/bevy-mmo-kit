use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat},
    shader::ShaderRef,
};
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, PartialEq)]
#[bind_group_data(PlantKey)]
pub struct Grass {
    #[texture(0)]
    #[sampler(1)]
    diffuse: Handle<Image>,
    #[texture(2)]
    #[sampler(3)]
    light: Handle<Image>,
    // 绑定 4 按字段顺序上传。风动和接触形变读取前 39 个 vec4，天气数据接在其后。
    #[uniform(4)]
    params: Vec4,
    #[uniform(4)]
    ground: Vec4,
    #[uniform(4)]
    contacts: [Vec4; 37],
    #[texture(8)]
    coverage: Option<Handle<Image>>,
    exact_coverage: bool,
    billboard: bool,
    #[cfg(feature = "ground-weather")]
    #[uniform(4)]
    pub(crate) snow: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(12)]
    #[sampler(13)]
    pub(crate) snow_mask: Option<Handle<Image>>,
    #[cfg(feature = "ground-weather")]
    #[uniform(4)]
    pub(crate) roof_grid: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(14)]
    pub(crate) roof: Option<Handle<Image>>,
}

#[test]
fn grass_binding_4_bytes() {
    // 校验绑定 4 中所有向量的真实偏移，尤其是接触记录之后的天气起点。
    let contacts = std::array::from_fn(|i| Vec4::splat((i + 1) as f32));
    let mut buffer = bevy::render::render_resource::encase::UniformBuffer::new(Vec::<u8>::new());
    buffer.write(&_GrassAsBindGroupUniformStructBindGroup4 {
        params: &Vec4::X,
        ground: &Vec4::Y,
        contacts: &contacts,
        #[cfg(feature = "ground-weather")]
        snow: &Vec4::Z,
        #[cfg(feature = "ground-weather")]
        roof_grid: &Vec4::W,
    }).unwrap();
    let count = if cfg!(feature = "ground-weather") { 41 } else { 39 };
    let expected: Vec<_> = [Vec4::X, Vec4::Y].into_iter().chain(contacts).chain([Vec4::Z, Vec4::W]).take(count)
        .flat_map(|row| row.to_array()).flat_map(f32::to_le_bytes).collect();
    assert_eq!(buffer.into_inner(), expected);
}

/// 一个局部接触体。坐标使用实际世界中的脚底位置，正向为行进朝向。
#[derive(Clone, Copy)]
pub struct Contact {
    pub entity: Entity,
    pub feet: Vec3,
    pub forward: Vec2,
    pub mounted: bool,
}

/// 每个观察者优先处理离焦点最近的八个接触体，保留前帧形变供运动矢量使用。
#[derive(Default)]
pub struct Contacts {
    eye: Option<(Vec3, bool)>,
    last_view: [Vec4; 2],
    tails: Vec<(Entity, Vec3)>,
    data: [Vec4; 32],
}

impl Contacts {
    /// 只在对应主镜头下推开挡住人物的叶片，反射与光源视图仍绘制完整轮廓。
    pub fn protect_view(&mut self, eye: Vec3, mounted: bool) {
        self.eye = Some((eye, mounted));
    }

    pub fn update(&mut self, grass: &mut Assets<Grass>, dt: f32, center: Vec3, bodies: impl Iterator<Item = Contact>) {
        let mut near: Vec<_> = bodies.filter(|c| c.feet.distance_squared(center) < 24. * 24.).collect();
        near.sort_unstable_by(|a, b| a.feet.distance_squared(center).total_cmp(&b.feet.distance_squared(center)).then(a.entity.cmp(&b.entity)));
        near.truncate(8);
        let mut data = [Vec4::ZERO; 32];
        data[16..].copy_from_slice(&self.data[..16]);
        let mut tails = Vec::with_capacity(near.len());
        for (i, c) in near.into_iter().enumerate() {
            let old = self.tails.iter().find(|(id, _)| *id == c.entity).map_or(c.feet, |p| p.1);
            // 跨图或瞬移不能压出横贯地图的痕迹。正常离开时尾端在约半秒内收回。
            let lag = if old.distance_squared(c.feet) > 25. { Vec3::ZERO } else { (old - c.feet) * (-dt * 5.5).exp() };
            let tail = if lag.length_squared() < 0.0001 { c.feet } else { c.feet + lag };
            tails.push((c.entity, tail));
            let forward = c.forward.normalize_or_zero();
            let axis = Vec3::new(forward.x, 0., forward.y);
            let (half, radius, height) = if c.mounted { (0.68, 1.08, 2.35) } else { (0.12, 0.77, 1.72) };
            data[i * 2] = (c.feet + axis * half).extend(radius);
            data[i * 2 + 1] = (tail - axis * half).extend(height);
        }
        self.tails = tails;
        // 前后两帧扫过的范围合并成一个包围盒。远处的草只需一次范围判断。
        let mut contact_data = [Vec4::ZERO; 37];
        contact_data[..32].copy_from_slice(&data);
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        for pair in data.chunks_exact(2).filter(|pair| pair[0].w > 0.) {
            let r = Vec2::splat(pair[0].w);
            min = min.min(pair[0].xz().min(pair[1].xz()) - r);
            max = max.max(pair[0].xz().max(pair[1].xz()) + r);
        }
        contact_data[32] = Vec4::new(min.x, min.y, max.x, max.y);
        if let Some((eye, mounted)) = self.eye.take() {
            contact_data[33] = eye.extend(1.);
            contact_data[34] = center.extend(if mounted { 1. } else { 0. });
        }
        contact_data[35..].copy_from_slice(&self.last_view);
        self.last_view.copy_from_slice(&contact_data[33..35]);
        // 新载入的地块也要收到静止人物的位置；静止时不反复标记材质变更。
        let changed: Vec<_> = grass.iter().filter_map(|(id, g)| (g.contacts != contact_data).then_some(id)).collect();
        for id in changed {
            grass.get_mut(id).unwrap().contacts = contact_data;
        }
        self.data = data;
    }
}

#[test]
fn contacts_track_feet_and_recover_after_passage() {
    let mut assets = Assets::default();
    let handle = assets.add(Grass::patch(default(), default(), Vec2::ZERO, Vec2::ONE, [0.; 3], Shape::Cross));
    let mut state = Contacts::default();
    let actor = |x, mounted| Contact { entity: Entity::PLACEHOLDER, feet: Vec3::X * x, forward: Vec2::X, mounted };
    let mut tick = |state: &mut Contacts, c| state.update(&mut assets, 1. / 60., Vec3::ZERO, std::iter::once(c));
    tick(&mut state, actor(0., false));
    let first = state.data[0];
    tick(&mut state, actor(1., true));
    assert_eq!(state.data[16], first);
    assert!(state.data[0].w > first.w && state.data[1].x < 0.);
    for _ in 0..90 {
        tick(&mut state, actor(1., true));
    }
    assert!((state.data[1].x - 0.32).abs() < 0.001);
    tick(&mut state, actor(12., true));
    assert!(state.data[1].x > 11.);
    state.update(&mut assets, 0.1, Vec3::ZERO, std::iter::empty());
    assert_eq!(assets.get(&handle).unwrap().contacts[0].w, 0.);
}

impl Grass {
    pub fn patch(diffuse: Handle<Image>, light: Handle<Image>, min: Vec2, size: Vec2, wind: [f32; 3], shape: Shape) -> Self {
        Self {
            diffuse,
            light,
            params: Vec4::new(0.38, wind[0], wind[1], wind[2]),
            ground: Vec4::new(min.x, -min.y, size.x, size.y),
            contacts: [Vec4::ZERO; 37],
            coverage: None,
            exact_coverage: false,
            billboard: shape == Shape::Billboard,
            #[cfg(feature = "ground-weather")]
            snow: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow_mask: None,
            #[cfg(feature = "ground-weather")]
            roof_grid: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            roof: None,
        }
    }
    pub fn with_coverage(mut self, coverage: Handle<Image>) -> Self {
        self.coverage = Some(coverage);
        self.exact_coverage = true;
        self
    }

    pub fn crown(diffuse: Handle<Image>, light: Handle<Image>, coverage: Option<Handle<Image>>, lighting: f32, cutoff: f32) -> Self {
        Self {
            contacts: [Vec4::ZERO; 37],
            diffuse,
            light,
            coverage,
            params: Vec4::new(cutoff, 0., 0., lighting),
            ground: Vec4::ZERO,
            exact_coverage: false,
            billboard: false,
            #[cfg(feature = "ground-weather")]
            snow: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow_mask: None,
            #[cfg(feature = "ground-weather")]
            roof_grid: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            roof: None,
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
        // 级联阴影使用光源机位，保留实际风动和接触形变，编译时移除镜头让位计算。
        if !key.mesh_key.contains(bevy::pbr::MeshPipelineKey::UNCLIPPED_DEPTH_ORTHO) {
            desc.vertex.shader_defs.push("LENS_BEND".into());
        }
        if key.bind_group_data.crown {
            desc.vertex.shader_defs.push("TREE_CROWN".into());
        }
        if let Some(fragment) = desc.fragment.as_mut() {
            fragment.shader_defs.push("FOLIAGE".into());
            #[cfg(feature = "ground-weather")]
            fragment.shader_defs.push("WEATHER_ROOF".into());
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    Billboard,
    Cross,
    Tuft,
    /// 保留宽叶的草根与叶尖，省去中间一排顶点。
    CompactTuft,
}

/// 每簇沿用场景位置、半宽方向、高度和颜色。高度查询接收 Bevy 世界坐标。
pub fn mesh(stems: impl ExactSizeIterator<Item = [f32; 9]>, min: Vec2, size: Vec2, shape: Shape, elevation: impl Fn(Vec3) -> f32) -> Mesh {
    build::<false>(stems, min, size, shape, elevation)
}

// 分区首遍只需要精确的顶点位置和贴坡高度。其余属性在该区真正进入视野时生成。
pub(super) fn build<const BOUNDS: bool>(stems: impl ExactSizeIterator<Item = [f32; 9]>, min: Vec2, size: Vec2, shape: Shape, elevation: impl Fn(Vec3) -> f32) -> Mesh {
    let count = stems.len();
    let billboard = shape == Shape::Billboard;
    let compact = shape == Shape::CompactTuft;
    let tuft = compact || shape == Shape::Tuft;
    let n = count
        * if billboard {
            4
        } else if tuft && !compact {
            12
        } else {
            8
        };
    let mut pos = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(if BOUNDS { 0 } else { n });
    let mut uv = Vec::with_capacity(n);
    let mut roots = Vec::with_capacity(if BOUNDS { 0 } else { n });
    let mut colors = Vec::with_capacity(if BOUNDS { 0 } else { n });
    let mut indices = Vec::with_capacity(if BOUNDS { 0 } else { count } * if tuft && !compact { 24 } else { 12 });
    for [x, y, z, dx, dz, h, r, g, b] in stems {
        let first = pos.len();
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
            if !BOUNDS { normals.extend([normal.to_array(); 4]); }
            uv.extend([[0., 1.], [1., 1.], [1., 0.], [0., 0.]]);
            if !BOUNDS { roots.extend([root; 4]); }
            if !BOUNDS { colors.extend([[r, g, b, 1.]; 4]); }
            if !BOUNDS { indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]); }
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
                    if compact && row == 1 { continue; }
                    // 四面草的顶点顺序与交叉草一致，后续抽稀保留整丛。
                    for sign in if compact && row == 2 { [1., -1.] } else { [-1., 1.] } {
                        let edge = dir * (sign * width);
                        let p = if row == 0 { if sign < 0. { left } else { right } } else { stem + edge + Vec3::Y * (h * t) + arc * (t * t) };
                        pos.push(p.to_array());
                        if !BOUNDS { normals.push((up.lerp(Vec3::Y, t) + spread * sign + across * (t * 0.36)).normalize().to_array()); }
                        uv.push([0.5 + sign * 0.5, 1. - t]);
                        if !BOUNDS { roots.push(root); }
                        if !BOUNDS { colors.push([r, g, b, 0.]); }
                    }
                }
                if !BOUNDS && compact {
                    indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
                } else if !BOUNDS { indices.extend([i, i + 1, i + 3, i, i + 3, i + 2, i + 2, i + 3, i + 5, i + 2, i + 5, i + 4]); }
                continue;
            }
            if !BOUNDS { normals.extend([up - spread, up + spread, Vec3::Y + spread, Vec3::Y - spread].map(|v| v.normalize().to_array())); }
            pos.extend([left, right, top + dir, top - dir].map(|p| p.to_array()));
            uv.extend([[0., 1.], [1., 1.], [1., 0.], [0., 0.]]);
            if !BOUNDS { roots.extend([root; 4]); }
            if !BOUNDS { colors.extend([[r, g, b, 1.]; 4]); }
            if !BOUNDS { indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]); }
        }
        // 与顶点着色器使用相同的根部坐标。把固定的倾斜、色调和铺贴在装配时算一次。
        // 顶点色的 W 留给阵风初始相位，纹理的透明裁切仍沿用原素材。
        let root_world = (Vec2::from(root) - Vec2::Y) * size + Vec2::new(min.x, -min.y);
        let seed = root_world.dot(Vec2::new(11.79, 27.41));
        let lean = Vec2::new(seed.sin(), (seed * 1.57).cos());
        let curl = seed.cos();
        let meadow = root_world.dot(Vec2::new(0.72, -0.54)).sin();
        let pigment = if tuft { Vec3::new(0.90 + 0.24 * meadow + 0.12 * lean.y, 1.12, 1.68 - 0.24 * meadow) } else { Vec3::ONE };
        for i in first..pos.len() {
            let mut p = Vec3::from(pos[i]);
            let height = 1. - uv[i][1];
            let phase = seed + (p.xz() - root_world).dot(Vec2::new(1.3, 2.1));
            let rise = if tuft { 0.17 * curl + 0.13 * phase.sin() } else { 0.09 * curl };
            p += Vec3::new(lean.x * 0.18 * height, rise, lean.y * 0.22 * height) * height;
            if tuft {
                p.y -= 0.065 * uv[i][1];
                uv[i][0] = uv[i][0] * (2.12 + 0.43 * lean.x) + 0.43 * lean.y;
            }
            pos[i] = p.to_array();
            if BOUNDS { continue; }
            let leaf = Vec3::new(0.73, 0.89, 1.16).lerp(Vec3::new(1.22, 1.12, 0.85), height);
            let light = (0.51 + 0.90 * height) * (1. + 0.15 * lean.y + 0.14 * meadow);
            colors[i] = (Vec3::new(r, g, b) * leaf * pigment * light)
                .extend(phase.rem_euclid(std::f32::consts::TAU)).to_array();
        }
    }
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    if BOUNDS { return mesh; }
    mesh.with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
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
    fn bounds_pass_uses_the_same_positions_without_vertex_channels() {
        let rows = [[3., 1., -2., 0.5, 0.2, 0.8, 0.6, 0.7, 0.4], [4., 2., -1., -0.1, 0.6, 0.4, 0.8, 0.6, 0.7]];
        for shape in [Shape::Billboard, Shape::Cross, Shape::Tuft, Shape::CompactTuft] {
            let y = |p: Vec3| p.x * 0.3 + p.z * 0.1;
            let full = mesh(rows.into_iter(), Vec2::ZERO, Vec2::splat(5.), shape, y);
            let bounds = build::<true>(rows.into_iter(), Vec2::ZERO, Vec2::splat(5.), shape, y);
            assert_eq!(bounds.attributes().count(), 1);
            assert!(bounds.indices().is_none());
            assert_eq!(full.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().get_bytes(),
                       bounds.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().get_bytes());
        }
    }

    #[test]
    fn compact_tuft_keeps_tip_foot_attributes_and_winding() {
        let make = |shape| mesh([[3., 0.9, -2., 0.5, -0.2, 0.8, 0.7, 0.9, 1.]].into_iter(),
            Vec2::ZERO, Vec2::splat(100.), shape, |p| p.x*0.12);
        let full = make(Shape::Tuft);
        let compact = make(Shape::CompactTuft);
        assert_eq!(full.indices().unwrap().len(), 24);
        assert_eq!(compact.indices().unwrap().len(), 12);
        let order = [0,1,5,4,6,7,11,10];
        for (attr, values) in full.attributes() {
            let source = values.get_bytes();
            let target = compact.attribute(attr.id).unwrap().get_bytes();
            let stride = source.len()/12;
            for (i, j) in order.into_iter().enumerate() {
                assert_eq!(&target[i*stride..(i+1)*stride], &source[j*stride..(j+1)*stride]);
            }
        }
        assert!(compact.indices().unwrap().iter().map(|j| order[j]).eq([0,1,5,0,5,4,6,7,11,6,11,10]));
    }

    #[test]
    fn tuft_bakes_static_root_pose_and_preserves_billboard_geometry() {
        use bevy::mesh::VertexAttributeValues;
        let make = |shape| mesh(
            [[0., 0., 0., 1., 0., 1., 1., 1., 1.]].into_iter(),
            Vec2::ZERO, Vec2::splat(100.), shape, |_| 0.,
        );
        let tuft = make(Shape::Tuft);
        let Some(VertexAttributeValues::Float32x3(pos)) = tuft.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("草簇缺少位置") };
        let Some(VertexAttributeValues::Float32x2(uv)) = tuft.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!("草簇缺少贴图坐标") };
        let Some(VertexAttributeValues::Float32x4(colors)) = tuft.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!("草簇缺少颜色") };
        assert!(Vec3::from(pos[0]).abs_diff_eq(Vec3::new(-0.72, -0.14, 0.), 0.000001));
        assert_eq!(uv[0], [0.43, 1.]);
        assert!((colors[0][3].sin() - (-0.72_f32 * 1.3).sin()).abs() < 0.00001);
        let billboard = make(Shape::Billboard);
        let Some(VertexAttributeValues::Float32x3(pos)) = billboard.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("公告板缺少位置") };
        assert_eq!(pos[0], [-1., 0., -1.]);
    }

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
