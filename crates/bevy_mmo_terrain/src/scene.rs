//! 场景装配：地表材质、地物批次的材质复用与挂接、草簇种植。
//! 贴图、原始遮罩与每批的外观分类由游戏侧给出，引擎不读取任何游戏的资源目录。
use crate::gate_anim::{Gate, MovingGate};
use crate::grass::{self, Grass, Shape};
use crate::river::River;
use crate::scenery;
use scenery::pages::{Instance, Page, Pages, Reader, TerrainLod, read_levels};
pub use crate::sight::Sight;
use crate::surface::Surface;
use crate::terrain as ground_mesh;
use bevy::{
    camera::{primitives::{Aabb, MeshAabb}, visibility::VisibilityRange},
    light::NotShadowCaster,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline, MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
};
use std::collections::HashMap;

/// 本次场景生成的地表、地物与草簇，切图时由游戏侧整体清除。
#[derive(Component, Clone)]
pub struct Landscape;

/// 静态空间块。来源只持有紧凑原始数据，靠近时由 LodPlugin 重建，不持有网格句柄。
#[derive(Component)]
pub struct LandscapeChunk {
    pub bounds: Aabb,
    parts: Vec<BuildMesh>,
    compact_colors: bool,
}
enum BuildMesh {
    Local(Box<dyn Fn() -> Mesh + Send + Sync>),
    Stream(Instance),
    Height(Option<(Page,u32)>, Box<dyn Fn() -> Mesh + Send + Sync>),
    Stems(Page, Box<dyn Fn(&[u8]) -> Mesh + Send + Sync>),
}

impl LandscapeChunk {
    pub fn rebuild(&self) -> Mesh {
        self.rebuild_with(&Pages::new())
    }

    pub fn pages(&self) -> impl Iterator<Item = Page> + '_ {
        self.parts.iter().flat_map(|part| match part {
            BuildMesh::Stream(instance) => [instance.geometry_page().filter(|p| *p != instance.page()), Some(instance.page())],
            BuildMesh::Stems(page, _) => [Some(*page), None],
            BuildMesh::Height(entry, _) => [entry.map(|v| v.0), None],
            _ => [None, None],
        }).flatten()
    }

    /// 由按空间页加载的实例创建独立地块，视野与阴影均使用原网格的包围盒。
    pub fn spatial(instance: Instance) -> Self {
        let (lo, hi) = instance.extent().expect("需要空间分块地物");
        Self { bounds: Aabb::from_min_max(lo, hi), parts: vec![BuildMesh::Stream(instance)], compact_colors: false }
    }

    /// 用共用拓扑对实例候选分组，最终提交前仍需匹配材质和当前分档。
    pub fn topology(&self) -> Option<&[u8]> {
        match self.parts.as_slice() {
            [BuildMesh::Stream(instance)] if instance.prototype.is_none() && !instance.topology().is_empty() => Some(instance.topology()),
            _ => None,
        }
    }

    pub fn prototype(&self) -> Option<(usize, Vec3)> {
        match self.parts.as_slice() {
            [BuildMesh::Stream(instance)] => instance.prototype,
            _ => None,
        }
    }

    pub fn instance(mesh: &Mesh, instance: Instance) -> Self {
        Self { bounds: mesh.get_aabb().expect("地物缺少顶点"), parts: vec![BuildMesh::Stream(instance)], compact_colors: false }
    }

    pub fn terrain(heights: std::sync::Arc<[f32]>, grid: [usize; 2], origin: Vec2, size: Vec2) -> impl Iterator<Item = Self> {
        ground_mesh::tiles(&heights, grid, origin, size).map(move |tile| {
            let bounds = tile.bounds(&heights);
            let h = heights.clone();
            Self { bounds, parts: vec![BuildMesh::Local(Box::new(move || tile.build(&h)))], compact_colors: false }
        })
    }

    pub fn is_baked_terrain(&self) -> bool {
        matches!(self.parts.as_slice(), [BuildMesh::Height(_, _)])
    }

    pub fn terrain_lod(heights: std::sync::Arc<[f32]>, grid: [usize; 2], origin: Vec2, size: Vec2, lod: TerrainLod) -> impl Iterator<Item = Self> {
        ground_mesh::tiles(&heights, grid, origin, size).zip(lod.into_tiles(grid)).map(move |(tile, entry)| {
            let bounds = tile.bounds(&heights);
            let h = heights.clone();
            Self { bounds, parts: vec![BuildMesh::Height(entry, Box::new(move || tile.build(&h)))], compact_colors: false }
        })
    }

    /// 合批仅改变基址。沿用原批的各档索引；某一批没有简化时保留它上一档的完整三角形。
    pub fn baked_levels(&self, mesh: &Mesh, pages: &Pages, compact: bool) -> Result<Option<[Vec<u32>;2]>, String> {
        let Some(indices) = mesh.indices() else { return Ok(None) };
        if let [BuildMesh::Height(entry, _)] = self.parts.as_slice() {
            return read_levels(*entry, pages, mesh.count_vertices(), indices.len()).map(Some);
        }
        let mut ranges = Vec::new();
        let mut changed = [false; 2];
        let (mut base, mut begin) = (0usize, 0usize);
        for part in &self.parts {
            let BuildMesh::Stream(instance) = part else { return Ok(None) };
            let Some((n,m,entry)) = instance.baked(compact) else { return Ok(None) };
            let levels = read_levels(entry, pages, n, m)?;
            for i in 0..2 { changed[i] |= !levels[i].is_empty(); }
            ranges.push((base as u32, begin..begin+m, levels));
            base += n;
            begin += m;
        }
        if base != mesh.count_vertices() || begin != indices.len() {
            return Err(format!("LOD1 合批顶点 {base}/{}，索引 {begin}/{}", mesh.count_vertices(), indices.len()));
        }
        if ranges.len() == 1 { return Ok(Some(ranges.pop().unwrap().2)); }
        let mut out = [Vec::new(),Vec::new()];
        for i in 0..2 {
            if !changed[i] { continue; }
            for (base, range, levels) in &ranges {
                let ids = if levels[i].is_empty() { &levels[0] } else { &levels[i] };
                if ids.is_empty() {
                    match indices {
                        bevy::mesh::Indices::U16(data) => out[i].extend(data[range.clone()].iter().map(|&v| v as u32)),
                        bevy::mesh::Indices::U32(data) => out[i].extend_from_slice(&data[range.clone()]),
                    }
                } else {
                    out[i].extend(ids.iter().map(|id| base + id));
                }
            }
        }
        Ok(Some(out))
    }

    pub fn grass(seeds: Vec<[f32;9]>, min: Vec2, size: Vec2, shape: Shape, elevation: impl Fn(Vec3) -> f32) -> Self {
        let (mesh, build) = grass_part(seeds, min, size, shape, elevation);
        Self { bounds: mesh.get_aabb().expect("草簇缺少顶点"), parts: vec![build], compact_colors: false }
    }

    pub fn rebuild_with(&self, pages: &Pages) -> Mesh {
        let mut parts = self.parts.iter().map(|part| match part {
            BuildMesh::Local(build) | BuildMesh::Height(_, build) => build(),
            BuildMesh::Stream(instance) => instance.mesh(pages),
            BuildMesh::Stems(page, build) => build(&pages[page]),
        });
        let mut mesh = parts.next().expect("静态分区不能为空");
        for next in parts {
            mesh.merge(&next).expect("静态分区重建时网格布局发生变化");
        }
        // 只压缩标准范围内的颜色。带有高亮或用第四通道保存风相的整批保留原值。
        if self.compact_colors && let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
            && colors.iter().all(|c| c[3] == 1. && c[..3].iter().all(|v| (0.0..=1.0).contains(v)))
        {
            mesh.quantize_colors(bevy::mesh::AttributeQuantization::Unorm8).expect("静态颜色应为四分量");
        }
        mesh.compress_indices();
        mesh
    }
}

/// 裁切材质未给出阈值时使用的默认值。
pub const DEFAULT_CUTOFF: f32 = 0.45;

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[bind_group_data(TerrainKey)]
pub struct TerrainMaterial {
    #[texture(0, dimension = "2d_array")]
    #[sampler(1)]
    terrain_diffuse: Handle<Image>,
    #[texture(2, dimension = "2d_array")]
    #[sampler(3)]
    weights: Handle<Image>,
    #[texture(4)]
    lightmap: Handle<Image>,
    #[uniform(5)]
    scales: [Vec4; 3],
    #[uniform(5)]
    player: Vec4,
    #[texture(7, dimension = "2d_array")]
    #[sampler(8)]
    micro: Handle<Image>,
    #[uniform(5)]
    scales_y: [Vec4; 3],
    #[cfg(feature = "ground-weather")]
    #[uniform(5)]
    weather: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(12)]
    #[sampler(13)]
    snow_mask: Option<Handle<Image>>,
    #[cfg(feature = "ground-weather")]
    #[uniform(5)]
    roof_grid: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(14)]
    roof: Option<Handle<Image>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TerrainKey {
    extra_layers: bool,
    axial_scale: bool,
}

impl Material for TerrainMaterial {
    fn fragment_shader() -> ShaderRef {
        ground_mesh::surface_shader()
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            #[cfg(feature = "ground-weather")]
            fragment.shader_defs.push("TERRAIN_WEATHER".into());
            if key.bind_group_data.extra_layers {
                fragment.shader_defs.push("TERRAIN_EXTRA_LAYERS".into());
            }
            if key.bind_group_data.axial_scale {
                fragment.shader_defs.push("TERRAIN_AXIS_SCALE".into());
            }
        }
        Ok(())
    }
}

impl From<&TerrainMaterial> for TerrainKey {
    fn from(material: &TerrainMaterial) -> Self {
        Self { extra_layers: material.scales[2].z > 0., axial_scale: material.scales != material.scales_y }
    }
}

pub const MAX_TERRAIN_LAYERS: usize = 16;
const BASE_TERRAIN_LAYERS: usize = 12;

/// 第四张权重图对应的铺贴尺寸。三张权重图内的地形仍使用原材质和绑定布局。
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct TerrainFourthBlend {
    #[uniform(100)]
    scales: Vec4,
    #[uniform(100)]
    scales_y: Vec4,
}

impl MaterialExtension for TerrainFourthBlend {
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push("TERRAIN_FOURTH_BLEND".into());
        }
        Ok(())
    }
}

pub type ExtendedTerrain = ExtendedMaterial<TerrainMaterial, TerrainFourthBlend>;

/// 地表材质的输入。贴图由游戏侧按自己的资源目录与验收流程载入。
pub struct Ground {
    /// 地表颜色数组，层数与 `scales` 长度一致。
    pub diffuse: Handle<Image>,
    /// 每四层一张的权重图。
    pub weights: Handle<Image>,
    /// 烘焙光照图。
    pub lightmap: Handle<Image>,
    /// 微表面纹理。
    pub micro: Handle<Image>,
    /// 各层沿第一轴的铺贴尺寸，一到十六层。
    pub scales: Vec<f32>,
    /// 各层沿第二轴的铺贴尺寸，缺省时与 `scales` 相同。
    pub scales_y: Option<Vec<f32>>,
    /// 角色位置与朝向，零表示尚未进入场景。
    pub player: Vec4,
}

impl Ground {
    /// 按前十二层和第四组权重拆分材质参数，保持原图层与通道的对应关系。
    pub fn into_material(mut self) -> (TerrainMaterial, Option<TerrainFourthBlend>) {
        assert!((1..=MAX_TERRAIN_LAYERS).contains(&self.scales.len()), "地表层数 {} 超出范围", self.scales.len());
        if let Some(scales) = &self.scales_y {
            assert_eq!(scales.len(), self.scales.len(), "第二轴铺贴尺寸与层数不符");
        }
        let fourth = (self.scales.len() > BASE_TERRAIN_LAYERS).then(|| {
            let mut scales = [0.; 4];
            let tail = &self.scales[BASE_TERRAIN_LAYERS..];
            let count = tail.len();
            scales[..count].copy_from_slice(tail);
            self.scales.truncate(BASE_TERRAIN_LAYERS);
            let mut scales_y = scales;
            if let Some(axis) = &mut self.scales_y {
                scales_y[..count].copy_from_slice(&axis[BASE_TERRAIN_LAYERS..]);
                axis.truncate(BASE_TERRAIN_LAYERS);
            }
            TerrainFourthBlend { scales: Vec4::from_array(scales), scales_y: Vec4::from_array(scales_y) }
        });
        (TerrainMaterial::new(self), fourth)
    }
}

impl TerrainMaterial {
    pub fn new(ground: Ground) -> Self {
        assert!((1..=12).contains(&ground.scales.len()), "地表层数 {} 超出范围", ground.scales.len());
        if let Some(scales) = &ground.scales_y {
            assert_eq!(scales.len(), ground.scales.len(), "第二轴铺贴尺寸与层数不符");
        }
        let mut s = [0.; 12];
        s[..ground.scales.len()].copy_from_slice(&ground.scales);
        let mut sy = s;
        if let Some(scales) = &ground.scales_y {
            sy[..scales.len()].copy_from_slice(scales);
        }
        Self {
            terrain_diffuse: ground.diffuse,
            weights: ground.weights,
            lightmap: ground.lightmap,
            scales: [Vec4::from_slice(&s[0..4]), Vec4::from_slice(&s[4..8]), Vec4::from_slice(&s[8..])],
            player: ground.player,
            micro: ground.micro,
            scales_y: [Vec4::from_slice(&sy[0..4]), Vec4::from_slice(&sy[4..8]), Vec4::from_slice(&sy[8..])],
            #[cfg(feature = "ground-weather")]
            weather: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow_mask: None,
            #[cfg(feature = "ground-weather")]
            roof_grid: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            roof: None,
        }
    }
}

/// 接收环境帧的地表湿度、积雪与降雨。固定环境传零。
#[cfg(feature = "ground-weather")]
pub fn ground_weather(mats: &mut Assets<TerrainMaterial>, extended: &mut Assets<ExtendedTerrain>, weather: Vec4, mask: &Handle<Image>) {
    let changed = |previous: Vec4| (previous - weather).abs().max_element() >= 0.001
        || (weather == Vec4::ZERO && previous != Vec4::ZERO);
    macro_rules! update {
        ($assets:ident $(, $base:ident)?) => {
            if $assets.iter().any(|(_, m)| changed(m$(.$base)?.weather)
                || (weather.y > 0. && m$(.$base)?.snow_mask.as_ref() != Some(mask))) {
                // 保留全组原有的同步时机，仅跳过数据已相同的材质。
                let ids: Vec<_> = $assets.iter().filter_map(|(id, m)| {
                    (m$(.$base)?.weather != weather || m$(.$base)?.snow_mask.as_ref() != Some(mask)).then_some(id)
                }).collect();
                for id in ids {
                    let mut m = $assets.get_mut(id).unwrap();
                    m$(.$base)?.weather = weather;
                    m$(.$base)?.snow_mask = Some(mask.clone());
                }
            }
        };
    }
    update!(mats);
    update!(extended, base);
}

/// 生成地表分块网格并挂上地表材质。
pub fn spawn_terrain<M: Material>(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    land: &mut Assets<M>,
    material: M,
    heights: &[f32],
    grid: [usize; 2],
    origin: Vec2,
    size: Vec2,
) {
    let surface = land.add(material);
    for mesh in ground_mesh::chunks(heights, grid, origin, size) {
        commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), MeshMaterial3d(surface.clone())));
    }
}

/// 与 spawn_terrain 使用相同的分块。仅保留一份共享高度场，由 LodPlugin 装卸网格。
pub fn spawn_terrain_chunks<M: Material>(
    commands: &mut Commands, land: &mut Assets<M>, material: M, heights: &[f32],
    grid: [usize; 2], origin: Vec2, size: Vec2,
) {
    spawn_shared_terrain_chunks(commands, land, material, heights.into(), grid, origin, size);
}

/// 分区重建时复用导航和场景持有的同一份高度。
pub fn spawn_shared_terrain_chunks<M: Material>(
    commands: &mut Commands, land: &mut Assets<M>, material: M, heights: std::sync::Arc<[f32]>,
    grid: [usize; 2], origin: Vec2, size: Vec2,
) {
    let surface = land.add(material);
    for chunk in LandscapeChunk::terrain(heights, grid, origin, size) {
        commands.spawn((Landscape, chunk, MeshMaterial3d(surface.clone())));
    }
}

/// 使用与地物来自同一份目录的地形分档。
pub fn spawn_terrain_lod<M: Material>(
    commands: &mut Commands, land: &mut Assets<M>, material: M, heights: std::sync::Arc<[f32]>,
    grid: [usize; 2], origin: Vec2, size: Vec2, lod: Option<TerrainLod>,
) {
    let Some(lod) = lod else {
        return spawn_shared_terrain_chunks(commands, land, material, heights, grid, origin, size);
    };
    let surface = land.add(material);
    for chunk in LandscapeChunk::terrain_lod(heights, grid, origin, size, lod) {
        commands.spawn((Landscape, chunk, MeshMaterial3d(surface.clone())));
    }
}

/// 把角色位置与朝向写进所有地表材质。站立时避免每帧重新上传整套地形绑定。
pub fn player_shadow(mats: &mut Assets<TerrainMaterial>, hero: &Transform) {
    let player = player_pose(hero);
    // Assets::iter_mut 会发送材质更改事件，数值未变时不触碰材质。
    if mats.iter().any(|(_, m)| m.player != player) {
        for (_, m) in mats.iter_mut() {
            m.player = player;
        }
    }
}

pub fn extended_player_shadow(mats: &mut Assets<ExtendedTerrain>, hero: &Transform) {
    let player = player_pose(hero);
    if mats.iter().any(|(_, m)| m.base.player != player) {
        for (_, m) in mats.iter_mut() {
            m.base.player = player;
        }
    }
}

fn player_pose(hero: &Transform) -> Vec4 {
    let right = hero.rotation * Vec3::X;
    Vec4::new(hero.translation.x, hero.translation.z, right.x, right.z)
}

/// 一批地物的绘制方式。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Mode {
    /// 不透明结构件。
    Opaque,
    /// 按透明度阈值裁切。
    Mask,
    /// 保留贴图透明度并按视距排序。
    Blend,
    /// 瀑布，不投射阴影。
    Waterfall,
    /// 水面，按水体材质单独生成。
    Water,
}

/// 场景清单里的一批地物。
#[derive(Clone)]
pub struct Batch {
    pub texture: u32,
    pub mode: Mode,
    pub vertices: usize,
    pub indices: usize,
    /// 裁切阈值，缺省时用 [`DEFAULT_CUTOFF`]。
    pub cutoff: Option<f32>,
    /// 水面材质参数，仅 `Mode::Water` 使用。
    pub water: Option<River>,
    /// 机关门动画。
    pub gate: Option<Gate>,
    /// 跟随阻挡层姿态的可见门板。
    pub moving_gate: Option<i64>,
}

/// 原始遮罩的来源。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Coverage {
    /// 不使用原始遮罩。
    #[default]
    None,
    /// 场景包内与颜色图同尺寸的遮罩文件。
    Scene,
    /// 增强贴图自带的逐级透明度缓存。
    Canopy,
}

/// 游戏侧按贴图与场景给出的一批地物外观。
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    /// 零为普通受光；-1、-2 表示风动树冠；-3 交给表面着色器的第三种风动。
    pub lighting: f32,
    /// 贴图每级 mip 均完全不透明，裁切阈值不再下发。
    pub solid: bool,
    pub coverage: Coverage,
}

/// 贴图属于哪一类图集，由游戏侧决定文件名与载入方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Prop,
    Grass,
}

/// 游戏侧的场景贴图来源。
pub trait Sources {
    /// 启用后由 LodPlugin 按相机范围装卸静态网格。未安装插件的场景沿用原装配方式。
    fn partitioned(&self) -> bool { false }

    /// 供网络草簇在到达时按原网格贴坡，与地形共享同一份解码高度。
    fn grass_heights(&self) -> Option<(std::sync::Arc<[f32]>, [usize; 2])> { None }

    /// 只在装配时访问原始静态网格。游戏按场景标记屋顶，在合批和生成 LOD 之前投影。
    /// 只在常驻几何上调用。MSP2 打包时须标记要求同步读取三角面的批次。
    fn static_mesh(&mut self, _batch: &Batch, _mesh: &Mesh) {}

    /// 载入一张场景颜色贴图。`cutoff` 非空时按该阈值准备裁切透明度。
    fn texture(&mut self, stage: Stage, texture: u32, cutoff: Option<f32>) -> Handle<Image>;
    /// 按外观分类载入与颜色图同尺寸的原始遮罩。
    fn coverage(&mut self, stage: Stage, kind: Coverage, texture: u32, diffuse: &Handle<Image>) -> Option<Handle<Image>>;
}

/// 一次地物装配的输入。
pub struct Props<'a> {
    /// 场景名，只用于报错定位。
    pub name: &'a str,
    /// 批次与各自的外观分类，按 `bytes` 里的顺序排列。
    pub batches: &'a [(Batch, Look)],
    /// 合批后的顶点与索引数据。
    pub bytes: &'a [u8],
    /// 地物共用的烘焙光照图。
    pub light: Handle<Image>,
    /// 不透明结构件共用的微表面纹理。
    pub micro: Handle<Image>,
}

/// 逐批生成地物网格，并按贴图、绘制方式与阈值复用材质。
pub fn spawn_props(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<Surface>,
    foliage: &mut Assets<Grass>,
    props: Props<'_>,
    sources: &mut impl Sources,
) {
    spawn_props_with_batching(commands, meshes, materials, foliage, props, sources, false);
}

/// 同材质的相邻静态地物可以复用一次绘制提交。默认入口沿用原始批次。
pub fn spawn_props_with_batching(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<Surface>,
    foliage: &mut Assets<Grass>,
    props: Props<'_>,
    sources: &mut impl Sources,
    batch_static: bool,
) {
    let mut bytes = props.bytes;
    let mut sight = Sight::default();
    let mut palette = HashMap::new();
    let mut crowns = HashMap::new();
    let mut surface_batches = StaticBatches::default();
    let mut crown_batches = StaticBatches::default();
    let mut stream = (bytes.starts_with(b"MSP1") || bytes.starts_with(b"MSP2")).then(|| {
        assert!(sources.partitioned(), "地物分块需要启用分区加载");
        Reader::new(bytes, props.batches.len()).unwrap_or_else(|e| panic!("{} {e}", props.name))
    });
    let mut encoder = (stream.is_none() && sources.partitioned()).then(scenery::packed::Encoder::default);
    for (b, look) in props.batches {
        let before = bytes;
        let fixed = b.gate.is_none() && b.moving_gate.is_none() && matches!(b.mode, Mode::Opaque | Mode::Mask);
        let crown = b.mode == Mode::Mask && matches!(look.lighting, -1. | -2.);
        let (mesh, instance) = if let Some(reader) = &mut stream {
            reader.read_part(b.vertices, b.indices, fixed, !crown)
        } else {
            scenery::decode(&mut bytes, b.vertices, b.indices, fixed).map(|mesh| (Some(mesh), None))
        }.unwrap_or_else(|e| panic!("{} 贴图 {}：{e}", props.name, b.texture));
        if b.mode == Mode::Water {
            let mut mesh = mesh.expect("水面不参与静态分块");
            mesh.generate_tangents().expect("水面缺少有效 UV 或法线");
            let mut water = b.water.clone().unwrap_or_else(|| panic!("{} 贴图 {} 的水面缺少水材质参数，请重新转换地图", props.name, b.texture));
            water.texture = b.texture;
            let mut entity = commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), water, NotShadowCaster));
            if let Some(object) = b.moving_gate {
                entity.insert(MovingGate(object));
            }
            continue;
        }
        let cutoff = b.cutoff.unwrap_or(DEFAULT_CUTOFF);
        let transparent = matches!(b.mode, Mode::Blend | Mode::Waterfall);
        if let Some(source) = &instance {
            if let Some(mesh) = &mesh {
                sight.defer(mesh, source, crown);
            } else {
                sight.spatial(source, crown);
            }
        } else {
            sight.include(mesh.as_ref().unwrap(), b, look);
        }
        if fixed && let Some(mesh) = &mesh { sources.static_mesh(b, mesh); }
        let static_prop = batch_static && fixed && instance.as_ref().is_none_or(|i| i.prototype.is_none());
        let rebuild = encoder.as_mut().filter(|_| fixed).map(|encoder| {
            let packed = encoder.pack(&before[..before.len() - bytes.len()], b.vertices, b.indices);
            BuildMesh::Local(Box::new(move || packed.mesh()))
        }).or_else(|| instance.map(BuildMesh::Stream));
        let (geometry, bounds) = if let Some(mesh) = mesh {
            let bounds = (static_prop || rebuild.is_some()).then(|| mesh.get_aabb()).flatten();
            (Geometry::new(mesh, rebuild.filter(|_| bounds.is_some())), bounds)
        } else {
            let Some(BuildMesh::Stream(source)) = rebuild else { unreachable!() };
            let (lo, hi) = source.extent().unwrap();
            let part = Geometry::Deferred { vertices: source.vertices, parts: vec![BuildMesh::Stream(source)] };
            (part, Some(Aabb::from_min_max(lo, hi)))
        };
        if crown {
            // 同一个树冠图集被多个材质复用。前向、深度与阴影均要读各自的裁切阈值。
            let mat = crowns.entry((b.texture, cutoff.to_bits())).or_insert_with(|| {
                let diffuse = sources.texture(Stage::Prop, b.texture, Some(cutoff));
                let coverage = sources.coverage(Stage::Prop, look.coverage, b.texture, &diffuse);
                foliage.add(Grass::crown(diffuse, props.light.clone(), coverage, look.lighting, cutoff))
            });
            if static_prop {
                crown_batches.insert(geometry, mat, bounds);
            } else {
                geometry.spawn(commands, meshes, mat.clone(), bounds);
            }
            continue;
        }
        let lighting = if look.lighting == -3. { -3. } else { 0. };
        let mat = palette.entry((b.texture, b.mode, cutoff.to_bits())).or_insert_with(|| {
            let masked = b.mode == Mode::Mask;
            let diffuse = sources.texture(Stage::Prop, b.texture, masked.then_some(cutoff));
            let coverage = sources.coverage(Stage::Prop, look.coverage, b.texture, &diffuse);
            let alpha = match b.mode {
                Mode::Blend => 2.,
                Mode::Waterfall => 1.,
                _ => 0.,
            };
            materials.add(Surface {
                clockwise: false,
                coverage,
                tint: Vec4::ZERO,
                diffuse,
                detail: Some(props.light.clone()),
                micro: (b.mode == Mode::Opaque).then(|| props.micro.clone()),
                params: Vec4::new(if masked && !look.solid { cutoff } else { 0. }, 0., alpha, lighting),
                #[cfg(feature = "ground-weather")]
                snow: Vec4::new(0., 0., 0., if transparent || lighting == -3. { 0. } else { 1. }),
                #[cfg(feature = "ground-weather")]
                snow_mask: None,
                #[cfg(feature = "ground-weather")]
                roof_grid: Vec4::ZERO,
                #[cfg(feature = "ground-weather")]
                roof: None,
            })
        });
        if static_prop {
            surface_batches.insert(geometry, mat, bounds);
            continue;
        }
        let mut prop = geometry.spawn(commands, meshes, mat.clone(), bounds);
        if let Some(gate) = &b.gate {
            prop.insert(gate.clone());
        }
        if let Some(object) = b.moving_gate {
            prop.insert(MovingGate(object));
        }
        if transparent {
            prop.insert(NotShadowCaster);
        }
    }
    sight.finish();
    commands.insert_resource(sight);
    if let Some(reader) = stream {
        reader.finish().unwrap_or_else(|e| panic!("{} {e}", props.name));
    } else {
        assert!(bytes.is_empty(), "{} 地物数据多出 {} 字节", props.name, bytes.len());
    }
    if batch_static {
        let count = surface_batches.pending.len() + crown_batches.pending.len();
        let merged = surface_batches.merged + crown_batches.merged;
        surface_batches.spawn(commands, meshes);
        crown_batches.spawn(commands, meshes);
        info!("{} 静态地物合批 {} → {} 批", props.name, count + merged, count);
    }
}

/// 在切图或新材质加入时绑定屋顶高度图。移除遮挡时插入空的 WeatherRoof。
/// 使用原有天气 uniform，WebGL2 不新增 uniform buffer。
#[cfg(feature = "ground-weather")]
pub fn bind_weather_roof(
    roof: Res<bevy_mmo_environment::roof::WeatherRoof>,
    mut land: ResMut<Assets<TerrainMaterial>>,
    mut extended: ResMut<Assets<ExtendedTerrain>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut foliage: ResMut<Assets<Grass>>,
    mut added_land: MessageReader<AssetEvent<TerrainMaterial>>,
    mut added_extended: MessageReader<AssetEvent<ExtendedTerrain>>,
    mut added_surfaces: MessageReader<AssetEvent<Surface>>,
    mut added_foliage: MessageReader<AssetEvent<Grass>>,
) {
    macro_rules! bind {
        ($assets:ident, $added:ident $(, $base:ident)?) => {{
            if roof.is_changed() {
                $added.clear();
                let ids: Vec<_> = $assets.iter().filter_map(|(id, m)| {
                    (m$(.$base)?.roof_grid != roof.grid || m$(.$base)?.roof != roof.image).then_some(id)
                }).collect();
                for id in ids {
                    let mut material = $assets.get_mut(id).unwrap();
                    material$(.$base)?.roof_grid = roof.grid;
                    material$(.$base)?.roof = roof.image.clone();
                }
            } else if roof.image.is_some() {
                for event in $added.read() {
                    if let AssetEvent::Added { id } = *event
                        && let Some(mut material) = $assets.get_mut(id)
                        && (material$(.$base)?.roof_grid != roof.grid || material$(.$base)?.roof != roof.image)
                    {
                        material$(.$base)?.roof_grid = roof.grid;
                        material$(.$base)?.roof = roof.image.clone();
                    }
                }
            }
        }};
    }
    bind!(land, added_land);
    bind!(extended, added_extended, base);
    bind!(surfaces, added_surfaces);
    bind!(foliage, added_foliage);
}

/// 分层地表由场景指定当前句柄。与整组地表一样，遮罩更换也要更新。
#[cfg(feature = "ground-weather")]
pub fn layered_weather(
    assets: &mut Assets<crate::layers::LayeredTerrain>,
    handle: &Handle<crate::layers::LayeredTerrain>,
    weather: Vec4,
    mask: &Handle<Image>,
) {
    if assets.get(handle).is_some_and(|m| m.weather != weather
        || (weather.y > 0. && m.snow_mask.as_ref() != Some(mask)))
        && let Some(mut m) = assets.get_mut(handle)
    {
        m.weather = weather;
        m.snow_mask = Some(mask.clone());
    }
}

#[cfg(feature = "ground-weather")]
fn needs_snow(previous: f32, cover: f32, same_mask: bool) -> bool {
    previous != cover || (cover > 0. && !same_mask)
}

/// 两种地表共用相同的雪量档位。天气稳定时仅处理后到的地物与草簇。
#[cfg(feature = "ground-weather")]
#[derive(bevy::ecs::system::SystemParam)]
pub struct SceneryWeather<'w, 's> {
    surfaces: ResMut<'w, Assets<Surface>>,
    foliage: ResMut<'w, Assets<Grass>>,
    new_surfaces: MessageReader<'w, 's, AssetEvent<Surface>>,
    new_foliage: MessageReader<'w, 's, AssetEvent<Grass>>,
    bound: Local<'s, Option<(f32, AssetId<Image>)>>,
}

#[cfg(feature = "ground-weather")]
impl SceneryWeather<'_, '_> {
    pub fn sync(&mut self, weather: Vec4, mask: &Handle<Image>, new_scene: bool) {
        let cover = (weather.y * 128.).round() / 128.;
        let key = (cover, mask.id());
        if self.bound.as_ref() != Some(&key) || new_scene {
            self.new_surfaces.clear();
            self.new_foliage.clear();
            scenery_snow(&mut self.surfaces, &mut self.foliage, cover, mask);
            *self.bound = Some(key);
            return;
        }
        macro_rules! added {
            ($events:ident, $assets:ident, $eligible:expr) => {
                for event in self.$events.read() {
                    if let AssetEvent::Added { id } = *event
                        && let Some(m) = self.$assets.get(id)
                        && ($eligible)(m)
                        && needs_snow(m.snow.x, cover, m.snow_mask.as_ref() == Some(mask))
                    {
                        let mut material = self.$assets.get_mut(id).unwrap();
                        material.snow.x = cover;
                        material.snow_mask = Some(mask.clone());
                    }
                }
            };
        }
        added!(new_surfaces, surfaces, |m: &Surface| m.snow.w > 0.);
        added!(new_foliage, foliage, |_: &Grass| true);
    }
}

#[cfg(all(test, feature = "ground-weather"))]
#[test]
fn snow_rebinds_only_when_visible_or_cover_changed() {
    assert!(!needs_snow(0., 0., false));
    assert!(needs_snow(0., 0.5, false));
    assert!(!needs_snow(0.5, 0.5, true));
    assert!(needs_snow(0.5, 0.5, false));
    assert!(needs_snow(0.5, 0., true));
}

#[cfg(all(test, feature = "ground-weather"))]
#[test]
fn late_surfaces_and_crowns_receive_existing_snow_without_touching_characters() {
    let mut app = App::new();
    app.init_resource::<Assets<Surface>>()
        .init_resource::<Assets<Grass>>()
        .add_message::<AssetEvent<Surface>>()
        .add_message::<AssetEvent<Grass>>()
        .add_systems(Update, |mut binding: SceneryWeather| {
            binding.sync(Vec4::Y * 0.501, &Handle::default(), false);
        });
    app.update();
    let world = app.world_mut();
    let actor = Surface::actor(default(), None, None, 0., false);
    let mut wall = Surface::actor(default(), None, None, 0., false);
    wall.snow.w = 1.;
    let actor = world.resource_mut::<Assets<Surface>>().add(actor);
    let wall = world.resource_mut::<Assets<Surface>>().add(wall);
    let crown = world.resource_mut::<Assets<Grass>>().add(Grass::crown(default(), default(), None, 1., 0.5));
    for id in [actor.id(), wall.id()] {
        world.write_message(AssetEvent::Added { id });
    }
    world.write_message(AssetEvent::Added { id: crown.id() });
    app.update();
    let surfaces = app.world().resource::<Assets<Surface>>();
    assert_eq!(surfaces.get(&actor).unwrap().snow.x, 0.);
    assert_eq!(surfaces.get(&wall).unwrap().snow.x, 0.5);
    assert_eq!(app.world().resource::<Assets<Grass>>().get(&crown).unwrap().snow.x, 0.5);
}

/// 将同一份积雪量写入地物与植被。透明特效和角色不挂雪。
#[cfg(feature = "ground-weather")]
pub fn scenery_snow(surfaces: &mut Assets<Surface>, foliage: &mut Assets<Grass>, cover: f32, mask: &Handle<Image>) {
    let surfaces_to_update: Vec<_> = surfaces.iter()
        .filter(|(_, material)| material.snow.w > 0. && needs_snow(material.snow.x, cover, material.snow_mask.as_ref() == Some(mask)))
        .map(|(id, _)| id).collect();
    for id in surfaces_to_update {
        let mut material = surfaces.get_mut(id).unwrap();
        material.snow.x = cover;
        material.snow_mask = Some(mask.clone());
    }
    let plants_to_update: Vec<_> = foliage.iter()
        .filter(|(_, material)| needs_snow(material.snow.x, cover, material.snow_mask.as_ref() == Some(mask)))
        .map(|(id, _)| id).collect();
    for id in plants_to_update {
        let mut material = foliage.get_mut(id).unwrap();
        material.snow.x = cover;
        material.snow_mask = Some(mask.clone());
    }
}

// 分区模式在解码本批后只累计包围盒、顶点数与重建来源，避免进图时展开整张地图。
enum Geometry {
    Ready(Mesh),
    Deferred { vertices: usize, parts: Vec<BuildMesh> },
}

impl Geometry {
    fn new(mesh: Mesh, build: Option<BuildMesh>) -> Self {
        match build {
            Some(build) => Self::Deferred { vertices: mesh.count_vertices(), parts: vec![build] },
            None => Self::Ready(mesh),
        }
    }

    fn vertices(&self) -> usize {
        match self {
            Self::Ready(mesh) => mesh.count_vertices(),
            Self::Deferred { vertices, .. } => *vertices,
        }
    }

    fn merge_batch(&mut self, next: Self) {
        match (self, next) {
            (Self::Ready(mesh), Self::Ready(next)) => mesh.merge(&next).expect("静态地物布局不符"),
            (Self::Deferred { vertices, parts }, Self::Deferred { vertices: n, parts: extra }) => {
                *vertices += n;
                parts.extend(extra);
            }
            _ => panic!("静态合批的装配方式不一致"),
        }
    }

    fn spawn<'a, M: Material>(self, commands: &'a mut Commands, meshes: &mut Assets<Mesh>, material: Handle<M>, bounds: Option<Aabb>) -> bevy::ecs::system::EntityCommands<'a> {
        let mut entity = commands.spawn((Landscape, MeshMaterial3d(material)));
        match self {
            Self::Deferred { parts, .. } => {
                entity.insert(LandscapeChunk { bounds: bounds.expect("分区缺少包围盒"), parts, compact_colors: true });
            }
            Self::Ready(mesh) => { entity.insert(Mesh3d(meshes.add(mesh))); }
        }
        entity
    }
}

fn spawn_batch<'a, M: Material>(
    commands: &'a mut Commands, meshes: &mut Assets<Mesh>, mesh: Mesh, material: Handle<M>, build: Option<BuildMesh>,
) -> bevy::ecs::system::EntityCommands<'a> {
    let bounds = build.as_ref().and_then(|_| mesh.get_aabb());
    Geometry::new(mesh, build.filter(|_| bounds.is_some())).spawn(commands, meshes, material, bounds)
}

struct StaticBatches<M: Material> {
    pending: Vec<(Geometry, Handle<M>, Option<Aabb>)>,
    cells: HashMap<(AssetId<M>, IVec2), usize>,
    merged: usize,
    #[cfg(target_arch = "wasm32")]
    nearby: HashMap<(AssetId<M>, IVec2), Vec<usize>>,
}

impl<M: Material> Default for StaticBatches<M> {
    fn default() -> Self {
        Self { pending: Vec::new(), cells: HashMap::new(), merged: 0,
            #[cfg(target_arch = "wasm32")]
            nearby: HashMap::new(),
        }
    }
}

impl<M: Material> StaticBatches<M> {
    fn insert(&mut self, geometry: Geometry, material: &Handle<M>, bounds: Option<Aabb>) {
        #[cfg(not(target_arch = "wasm32"))]
        self.insert_geometry(geometry, material, 80., 64., bounds);
        #[cfg(target_arch = "wasm32")]
        self.insert_nearby(geometry, material, bounds);
    }

    // 已解码的同材质静态网格只合并提交，原三角面、索引、颜色和两套 UV 保持不变。
    // 检查相邻格子，避免格线把近邻拆成两次绘制。包围盒仍限制可见性和索引宽度。
    #[cfg(target_arch = "wasm32")]
    fn insert_nearby(&mut self, geometry: Geometry, material: &Handle<M>, bounds: Option<Aabb>) {
        if let Some(bounds) = bounds.filter(|bounds| (bounds.half_extents * 2.).max_element() <= 80.) {
            let cell = (Vec2::new(bounds.center.x, bounds.center.z) / 48.).floor().as_ivec2();
            let mut best = None;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let key = (material.id(), cell + IVec2::new(dx, dz));
                    for &index in self.nearby.get(&key).into_iter().flatten() {
                        let (batch, _, extent) = &self.pending[index];
                        let previous = extent.unwrap();
                        let min = previous.min().min(bounds.min());
                        let max = previous.max().max(bounds.max());
                        let size = max - min;
                        if size.max_element() > 80. || batch.vertices() + geometry.vertices() > u16::MAX as usize {
                            continue;
                        }
                        let score = size.length_squared();
                        if best.is_none_or(|(_, _, prev_score)| score < prev_score) {
                            best = Some((index, Aabb::from_min_max(min.into(), max.into()), score));
                        }
                    }
                }
            }
            if let Some((index, bounds, _)) = best {
                let (batch, _, extent) = &mut self.pending[index];
                batch.merge_batch(geometry);
                *extent = Some(bounds);
                self.merged += 1;
                return;
            }
            self.nearby.entry((material.id(), cell)).or_default().push(self.pending.len());
        }
        self.pending.push((geometry, material.clone(), bounds));
    }

    fn insert_in_cell(&mut self, mesh: Mesh, material: &Handle<M>, cell_width: f32, max_span: f32, build: Option<BuildMesh>) {
        let bounds = mesh.get_aabb();
        self.insert_geometry(Geometry::new(mesh, build.filter(|_| bounds.is_some())), material, cell_width, max_span, bounds);
    }

    fn insert_geometry(&mut self, geometry: Geometry, material: &Handle<M>, cell_width: f32, max_span: f32, bounds: Option<Aabb>) {
        if let Some(bounds) = bounds.filter(|b| (b.half_extents * 2.).max_element() <= max_span) {
            let cell = (Vec2::new(bounds.center.x, bounds.center.z) / cell_width).floor().as_ivec2();
            let key = (material.id(), cell);
            if let Some(&index) = self.cells.get(&key) {
                let (batch, _, extent) = &mut self.pending[index];
                let old = extent.unwrap();
                let min = old.min().min(bounds.min());
                let max = old.max().max(bounds.max());
                // 限制合批后的裁剪盒和索引宽度。合并的是已解码网格，法线、UV、颜色和绕序均沿用原值。
                if (max - min).max_element() <= max_span && batch.vertices() + geometry.vertices() <= u16::MAX as usize {
                    batch.merge_batch(geometry);
                    *extent = Some(Aabb::from_min_max(min.into(), max.into()));
                    self.merged += 1;
                    return;
                }
            }
            self.cells.insert(key, self.pending.len());
        }
        self.pending.push((geometry, material.clone(), bounds));
    }

    fn spawn(self, commands: &mut Commands, meshes: &mut Assets<Mesh>) {
        for (mesh, material, bounds) in self.pending {
            mesh.spawn(commands, meshes, material, bounds);
        }
    }
}

// 仅存原始草根与贴坡采样，重建沿用原簇朝向、颜色与风相。
fn grass_part(seeds: Vec<[f32;9]>, min: Vec2, size: Vec2, shape: Shape, elevation: impl Fn(Vec3) -> f32) -> (Mesh, BuildMesh) {
    let heights = std::cell::RefCell::new(Vec::with_capacity(seeds.len() * 4));
    let mesh = grass::build::<true>(seeds.iter().copied(), min, size, shape, |p| {
        let y = elevation(p);
        heights.borrow_mut().push(y);
        y
    });
    let heights = heights.into_inner();
    let build = move || {
        let index = std::cell::Cell::new(0);
        grass::mesh(seeds.iter().copied(), min, size, shape, |_| {
            let i = index.get();
            index.set(i + 1);
            heights[i]
        })
    };
    (mesh, BuildMesh::Local(Box::new(build)))
}

/// 植被清单里的一丛草。
#[derive(Clone, Copy, Debug)]
pub struct GrassPatch {
    pub texture: u32,
    /// 每丛九个小端浮点。
    pub count: usize,
    pub billboard: bool,
}

// 每批只保留文件摘要、种子片段和保守包围盒。只有对应页到达后才采样草根与创建顶点。
fn grass_page(row: &[u8], count: usize, shape: Shape, min: Vec2, size: Vec2,
    heights: std::sync::Arc<[f32]>, grid: [usize; 2]) -> (Geometry, Aabb) {
    let word = |i| u32::from_le_bytes(row[i..i+4].try_into().unwrap());
    let page = Page { digest: row[..32].try_into().unwrap(), len: word(32) as usize };
    let offset = word(36) as usize;
    let end = count.checked_mul(36).and_then(|n| offset.checked_add(n)).expect("草簇范围越界");
    assert!(count > 0 && count == word(40) as usize && offset % 36 == 0 && end <= page.len, "草簇分区范围无效");
    let point = |i| Vec3::new(f32::from_bits(word(i)), f32::from_bits(word(i+4)), f32::from_bits(word(i+8)));
    let (lo, hi) = (point(44), point(56));
    assert!(lo.is_finite() && hi.is_finite() && lo.cmple(hi).all(), "草簇分区包围盒无效");
    let vertices = count * match shape { Shape::Billboard => 4, Shape::Tuft => 12, Shape::Cross | Shape::CompactTuft => 8 };
    let build = BuildMesh::Stems(page, Box::new(move |data| {
        let rows = data[offset..end].chunks_exact(36).map(|row| {
            std::array::from_fn(|i| f32::from_le_bytes(row[i*4..i*4+4].try_into().unwrap()))
        });
        let limit = Vec2::new((grid[0]-1) as f32, (grid[1]-1) as f32);
        grass::mesh(rows, min, size, shape, |p| {
            ground_mesh::height(&heights, grid, (Vec2::new(p.x, -p.z)-min) / size * limit)
        })
    }));
    (Geometry::Deferred { vertices, parts: vec![build] }, Aabb::from_min_max(lo, hi))
}

/// 按清单生成草簇网格，并按贴图与朝向方式复用材质。
#[allow(clippy::too_many_arguments)]
pub fn spawn_grass(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    foliage: &mut Assets<Grass>,
    patches: &[GrassPatch],
    raw: &[u8],
    min: Vec2,
    size: Vec2,
    wind: [f32; 3],
    distance: f32,
    cutoff: f32,
    light: Handle<Image>,
    shape: impl Fn(&GrassPatch) -> Shape,
    coverage: impl Fn(&GrassPatch) -> Coverage,
    sources: &mut impl Sources,
    elevation: impl Fn(Vec3) -> f32,
) {
    let expected = patches.iter().map(|b| b.count * 36).sum::<usize>();
    let field = if raw.starts_with(b"\xff\xff\xff\xffGSP1") {
        assert!(sources.partitioned() && raw.len() == 16 + 68 * patches.len(), "植被分区索引长度无效");
        assert_eq!(u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize, patches.len(), "植被分区数不符");
        assert_eq!(u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize, expected, "植被分区总长度不符");
        let (heights, grid) = sources.grass_heights().expect("植被分区缺少共享高度");
        assert!(grid[0] >= 2 && grid[1] >= 2 && grid[0].checked_mul(grid[1]) == Some(heights.len()), "植被地形网格无效");
        Some((heights, grid))
    } else {
        assert_eq!(raw.len(), expected, "植被数量与清单不符");
        None
    };
    let mut floats = raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()));
    let mut palette = HashMap::new();
    let mut merged = StaticBatches::default();
    let range = VisibilityRange { start_margin: 0.0..0.0, end_margin: distance..distance, use_aabb: true };
    for (index, patch) in patches.iter().enumerate() {
        let shape = shape(patch);
        let mat = palette.entry((patch.texture, shape)).or_insert_with(|| {
            let diffuse = sources.texture(Stage::Grass, patch.texture, Some(cutoff));
            let mask = sources.coverage(Stage::Grass, coverage(patch), patch.texture, &diffuse);
            let mut material = Grass::patch(diffuse, light.clone(), min, size, wind, shape);
            if let Some(mask) = mask {
                material = material.with_coverage(mask);
            }
            foliage.add(material)
        });
        if let Some((heights, grid)) = &field {
            let (geometry, bounds) = grass_page(&raw[16+68*index..][..68], patch.count, shape, min, size, heights.clone(), *grid);
            if patch.billboard {
                geometry.spawn(commands, meshes, mat.clone(), Some(bounds)).insert((range.clone(), NotShadowCaster));
            } else {
                merged.insert_geometry(geometry, mat, 36., 36., Some(bounds));
            }
            continue;
        }
        let stems = (0..patch.count).map(|_| std::array::from_fn(|_| floats.next().unwrap()));
        let (mesh, rebuild) = if sources.partitioned() {
            let (mesh, build) = grass_part(stems.collect(), min, size, shape, &elevation);
            (mesh, Some(build))
        } else {
            (grass::mesh(stems, min, size, shape, &elevation), None)
        };
        if patch.billboard {
            spawn_batch(commands, meshes, mesh, mat.clone(), rebuild).insert((range.clone(), NotShadowCaster));
        } else {
            // 小簇共用一次提交。空间范围比地物窄，保留草的细粒度剔除与切档。
            merged.insert_in_cell(mesh, mat, 36., 36., rebuild);
        }
    }
    if merged.merged > 0 {
        info!("草簇合批 {} → {} 批", merged.pending.len() + merged.merged, merged.pending.len());
    }
    for (mesh, mat, bounds) in merged.pending {
        mesh.spawn(commands, meshes, mat, bounds).insert(range.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenery::{HEADER, STRIDE};

    /// 一批最小地物：三个顶点、一个三角面，位置与 UV 都在原点。
    fn batch_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(STRIDE as u32).to_le_bytes());
        // 标志位 2 表示索引为 u16。
        bytes.extend_from_slice(&2u32.to_le_bytes());
        // 位置原点与步长、UV 与顶点色的最小值和步长全部为零。
        bytes.resize(HEADER, 0);
        bytes.extend_from_slice(&[0u16; 30].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        bytes.extend_from_slice(&[0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        bytes
    }

    #[derive(Default)]
    struct Counting {
        partitioned: bool,
        textures: Vec<(Stage, u32, Option<u32>)>,
        masks: Vec<(Stage, u32)>,
    }

    impl Sources for Counting {
        fn partitioned(&self) -> bool { self.partitioned }

        fn texture(&mut self, stage: Stage, texture: u32, cutoff: Option<f32>) -> Handle<Image> {
            self.textures.push((stage, texture, cutoff.map(f32::to_bits)));
            Handle::default()
        }

        fn coverage(&mut self, stage: Stage, kind: Coverage, texture: u32, _: &Handle<Image>) -> Option<Handle<Image>> {
            if kind == Coverage::None {
                return None;
            }
            self.masks.push((stage, texture));
            Some(Handle::default())
        }
    }

    fn batch(texture: u32, mode: Mode) -> Batch {
        Batch { texture, mode, vertices: 3, indices: 3, cutoff: None, water: None, gate: None, moving_gate: None }
    }

    #[test]
    fn terrain_material_pads_scales_and_derives_the_pipeline_key() {
        let image = Handle::default();
        let ground = |scales: Vec<f32>, scales_y: Option<Vec<f32>>| Ground {
            diffuse: image.clone(),
            weights: image.clone(),
            lightmap: image.clone(),
            micro: image.clone(),
            scales,
            scales_y,
            player: Vec4::ZERO,
        };
        let plain = TerrainMaterial::new(ground(vec![1., 2., 3.], None));
        assert_eq!(plain.scales, [Vec4::new(1., 2., 3., 0.), Vec4::ZERO, Vec4::ZERO]);
        assert_eq!(plain.scales, plain.scales_y);
        assert_eq!(TerrainKey::from(&plain), TerrainKey { extra_layers: false, axial_scale: false });
        // 第十一层占用第三组第三个分量，启用扩展层；两轴尺寸不同启用分轴铺贴。
        let wide = TerrainMaterial::new(ground((1..=11).map(|n| n as f32).collect(), Some((1..=11).map(|n| n as f32 * 2.).collect())));
        assert_eq!(wide.scales[2], Vec4::new(9., 10., 11., 0.));
        assert_eq!(TerrainKey::from(&wide), TerrainKey { extra_layers: true, axial_scale: true });

        let (base, fourth) = ground((1..=14).map(|n| n as f32).collect(), Some((1..=14).map(|n| n as f32 * 2.).collect())).into_material();
        let fourth = fourth.unwrap();
        assert_eq!(base.scales[2], Vec4::new(9., 10., 11., 12.));
        assert_eq!(fourth.scales, Vec4::new(13., 14., 0., 0.));
        assert_eq!(fourth.scales_y, Vec4::new(26., 28., 0., 0.));
        assert!(ground(vec![1.; 12], None).into_material().1.is_none());
    }

    #[test]
    fn props_reuse_materials_and_attach_gates() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<Surface>::default();
        let mut foliage = Assets::<Grass>::default();
        let mut sources = Counting::default();
        let plain = Look::default();
        let windy = Look { lighting: -1., ..Look::default() };
        let solid = Look { solid: true, coverage: Coverage::Scene, ..Look::default() };
        let batches = [
            (batch(10, Mode::Opaque), plain),
            (batch(10, Mode::Opaque), plain),
            (batch(11, Mode::Mask), windy),
            (batch(11, Mode::Mask), windy),
            (batch(12, Mode::Mask), solid),
            (Batch { gate: None, moving_gate: Some(7), ..batch(10, Mode::Waterfall) }, plain),
            (batch(10, Mode::Blend), plain),
        ];
        let bytes = batches.iter().flat_map(|_| batch_bytes()).collect::<Vec<_>>();
        {
            let mut commands = world.commands();
            spawn_props(
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut foliage,
                Props { name: "测试场景", batches: &batches, bytes: &bytes, light: Handle::default(), micro: Handle::default() },
                &mut sources,
            );
        }
        world.flush();
        // 同贴图同方式的批次共用一份材质；风动树冠单独成材质。
        assert_eq!(materials.len(), 4);
        assert_eq!(foliage.len(), 1);
        assert_eq!(meshes.len(), 7);
        let mut landscape = world.query::<&Landscape>();
        assert_eq!(landscape.iter(&world).count(), 7);
        let mut gates = world.query::<&MovingGate>();
        assert_eq!(gates.iter(&world).count(), 1);
        // 不透明件不带裁切阈值，裁切件带阈值；实心裁切件不再下发阈值但读取原始遮罩。
        assert_eq!(sources.textures, [
            (Stage::Prop, 10, None),
            (Stage::Prop, 11, Some(0.45f32.to_bits())),
            (Stage::Prop, 12, Some(0.45f32.to_bits())),
            (Stage::Prop, 10, None),
            (Stage::Prop, 10, None),
        ]);
        assert_eq!(sources.masks, [(Stage::Prop, 12)]);
        // 只有不透明结构件使用微表面纹理。
        assert_eq!(materials.iter().filter(|(_, m)| m.micro.is_some()).count(), 1);
        assert_eq!(materials.iter().filter(|(_, m)| m.alpha_mode() == AlphaMode::Blend).count(), 2);
        // 瀑布与混合面片均不投射阴影。
        let mut casters = world.query::<&NotShadowCaster>();
        assert_eq!(casters.iter(&world).count(), 2);
    }

    #[test]
    fn static_batches_keep_vertex_data_and_separate_materials_and_bounds() {
        let materials = Assets::<Surface>::default();
        let first = materials.reserve_handle();
        let other = materials.reserve_handle();
        let make_mesh = |x: f32| Mesh::from(Cuboid::from_size(Vec3::ONE)).transformed_by(Transform::from_xyz(x, 0., 0.));
        let original = make_mesh(0.);
        let adjacent = make_mesh(8.);
        let original_vertices = original.count_vertices();
        let index_count = original.indices().unwrap().len();
        let mut batches = StaticBatches::default();
        let insert = |batches: &mut StaticBatches<_>, mesh: Mesh, mat: &Handle<_>| {
            let bounds = mesh.get_aabb();
            batches.insert(Geometry::Ready(mesh), mat, bounds);
        };
        insert(&mut batches, original, &first);
        insert(&mut batches, adjacent, &first);
        insert(&mut batches, make_mesh(8.), &other);
        insert(&mut batches, make_mesh(72.), &first);
        assert_eq!(batches.pending.len(), 3);
        assert_eq!(batches.merged, 1);
        let (Geometry::Ready(combined), _, _) = &batches.pending[0] else { panic!("测试网格未装配") };
        assert_eq!(combined.count_vertices(), original_vertices * 2);
        let original = make_mesh(0.);
        let adjacent = make_mesh(8.);
        for attribute in [Mesh::ATTRIBUTE_POSITION, Mesh::ATTRIBUTE_NORMAL] {
            let points = |mesh: &Mesh| {
                let bevy::mesh::VertexAttributeValues::Float32x3(data) = mesh.attribute(attribute).unwrap() else { panic!("顶点属性格式错误") };
                data.clone()
            };
            assert_eq!(points(combined), [points(&original), points(&adjacent)].concat());
        }
        assert_eq!(combined.indices().unwrap().iter().skip(index_count).collect::<Vec<_>>(),
            adjacent.indices().unwrap().iter().map(|index| index + original_vertices).collect::<Vec<_>>());
    }

    #[test]
    fn adjacent_grass_batches_keep_faces_and_billboards_separate() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut foliage = Assets::<Grass>::default();
        let mut sources = Counting::default();
        let patches = [
            GrassPatch { texture: 5, count: 1, billboard: false },
            GrassPatch { texture: 5, count: 1, billboard: false },
            GrassPatch { texture: 5, count: 1, billboard: true },
        ];
        let raw: Vec<u8> = [4_f32, 8., 12.]
            .into_iter()
            .flat_map(|x| [x, 0., -4., 1., 0., 1., 1., 1., 1.])
            .flat_map(f32::to_le_bytes)
            .collect();
        {
            let mut commands = world.commands();
            spawn_grass(
                &mut commands,
                &mut meshes,
                &mut foliage,
                &patches,
                &raw,
                Vec2::ZERO,
                Vec2::splat(100.),
                [1., 1., 1.],
                115.,
                0.38,
                Handle::default(),
                |patch| if patch.billboard { Shape::Billboard } else { Shape::Cross },
                |_| Coverage::Scene,
                &mut sources,
                |_| 0.,
            );
        }
        world.flush();
        assert_eq!(foliage.len(), 2);
        assert_eq!(meshes.len(), 2);
        let mut face_counts: Vec<_> = meshes.iter().map(|(_, mesh)| mesh.indices().unwrap().len() / 3).collect();
        face_counts.sort_unstable();
        assert_eq!(face_counts, [2, 8]);
        assert_eq!(sources.textures, [(Stage::Grass, 5, Some(0.38f32.to_bits())), (Stage::Grass, 5, Some(0.38f32.to_bits()))]);
        assert_eq!(sources.masks, [(Stage::Grass, 5), (Stage::Grass, 5)]);
        // 面向相机的草丛不投射阴影。
        let mut casters = world.query::<&NotShadowCaster>();
        assert_eq!(casters.iter(&world).count(), 1);
    }

    #[test]
    fn grass_page_keeps_every_vertex_and_uses_its_own_span() {
        let seeds = [[3_f32, 2., -4., 0.42, -0.3, 1.2, 0.9, 0.4, 0.7]];
        let mut data = vec![0; 36];
        data.extend(seeds.into_iter().flatten().flat_map(f32::to_le_bytes));
        let heights: std::sync::Arc<[f32]> = [0., 2., 1., 4.].into();
        let size = Vec2::splat(10.);
        let mut row = vec![0; 32];
        row.extend([72u32, 36, 1].into_iter().flat_map(u32::to_le_bytes));
        row.extend([0_f32, -1., -8., 8., 8., 0.].into_iter().flat_map(f32::to_le_bytes));
        for shape in [Shape::Billboard, Shape::Cross, Shape::Tuft, Shape::CompactTuft] {
            let (Geometry::Deferred { parts, .. }, bounds) = grass_page(&row, 1, shape, Vec2::ZERO, size, heights.clone(), [2,2]) else { panic!() };
            let block = LandscapeChunk { bounds, parts, compact_colors: false };
            let pages = Pages::from([(block.pages().next().unwrap(), data.clone().into())]);
            let original = grass::mesh(seeds.into_iter(), Vec2::ZERO, size, shape, |p| {
                ground_mesh::height(&heights, [2,2], Vec2::new(p.x, -p.z) / size)
            });
            let mesh = block.rebuild_with(&pages);
            for (attr, values) in original.attributes() {
                assert_eq!(mesh.attribute(attr.id).unwrap().get_bytes(), values.get_bytes());
            }
            assert!(mesh.indices().unwrap().iter().eq(original.indices().unwrap().iter()));
        }
    }

    #[test]
    fn partitioned_grass_preserves_slope_wind_and_billboards() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut foliage = Assets::<Grass>::default();
        let mut sources = Counting { partitioned: true, ..default() };
        let patches = [false, false, true].map(|billboard| GrassPatch { texture: 7, count: 1, billboard });
        let seeds = [4_f32, 6., 7.].map(|x| [x, 1., -2., 0.4, -0.3, 1.2, 0.95, 0.97, 1.1]);
        let raw: Vec<_> = seeds.into_iter().flatten().flat_map(f32::to_le_bytes).collect();
        let slope = |p: Vec3| p.x * 0.15 - p.z * 0.1;
        let size = Vec2::splat(100.);
        spawn_grass(&mut world.commands(), &mut meshes, &mut foliage, &patches, &raw, Vec2::ZERO, size,
            [1.; 3], 115., 0.38, default(), |b| if b.billboard { Shape::Billboard } else { Shape::Tuft },
            |_| Coverage::None, &mut sources, slope);
        world.flush();
        assert!(meshes.is_empty());
        let mut blocks = world.query::<(&LandscapeChunk, Has<NotShadowCaster>)>();
        assert_eq!(blocks.iter(&world).count(), 2);
        for (block, billboard) in blocks.iter(&world) {
            let (rows, shape) = if billboard { (&seeds[2..], Shape::Billboard) } else { (&seeds[..2], Shape::Tuft) };
            let original = grass::mesh(rows.iter().copied(), Vec2::ZERO, size, shape, slope);
            for _ in 0..2 {
                let mesh = block.rebuild();
                for (attr, values) in original.attributes() {
                    assert_eq!(mesh.attribute(attr.id).unwrap().get_bytes(), values.get_bytes());
                }
                assert!(mesh.indices().unwrap().iter().eq(original.indices().unwrap().iter()));
            }
        }
    }

    #[test]
    fn partitioned_static_props_merge_but_moving_gates_keep_meshes() {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<Surface>::default();
        let mut foliage = Assets::<Grass>::default();
        let mut sources = Counting { partitioned: true, ..default() };
        let batches = [None, None, Some(9)].map(|moving_gate|
            (Batch { moving_gate, ..batch(7, Mode::Opaque) }, Look::default()));
        let bytes = batch_bytes().repeat(3);
        spawn_props_with_batching(&mut world.commands(), &mut meshes, &mut materials, &mut foliage,
            Props { name: "机关", batches: &batches, bytes: &bytes, light: default(), micro: default() }, &mut sources, true);
        world.flush();
        assert_eq!(meshes.len(), 1);
        assert_eq!(world.query_filtered::<&MovingGate, With<Mesh3d>>().single(&world).unwrap().0, 9);
        let chunk = world.query::<&LandscapeChunk>().single(&world).unwrap();
        let mesh = chunk.rebuild();
        assert_eq!(mesh.count_vertices(), 6);
        assert!(matches!(mesh.attribute(Mesh::ATTRIBUTE_COLOR), Some(bevy::mesh::VertexAttributeValues::Unorm8x4(_))));
        assert_eq!(mesh.indices().unwrap().iter().collect::<Vec<_>>(), [0, 2, 1, 3, 5, 4]);
    }
}
