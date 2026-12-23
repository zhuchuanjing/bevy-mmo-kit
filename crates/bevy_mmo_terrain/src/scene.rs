//! 场景装配：地表材质、地物批次的材质复用与挂接、草簇种植。
//! 贴图、原始遮罩与每批的外观分类由游戏侧给出，引擎不读取任何游戏的资源目录。
use crate::gate_anim::{Gate, MovingGate};
use crate::grass::{self, Grass, Shape};
use crate::river::River;
use crate::scenery;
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
    if mats.iter().any(|(_, material)| changed(material.weather)) {
        for (_, material) in mats.iter_mut() {
            material.weather = weather;
            material.snow_mask = Some(mask.clone());
        }
    }
    if extended.iter().any(|(_, material)| changed(material.base.weather)) {
        for (_, material) in extended.iter_mut() {
            material.base.weather = weather;
            material.base.snow_mask = Some(mask.clone());
        }
    }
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
    /// 只在装配时访问原始静态网格。游戏按场景标记屋顶，在合批和生成 LOD 之前投影。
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
    for (b, look) in props.batches {
        let fixed = b.gate.is_none() && b.moving_gate.is_none() && matches!(b.mode, Mode::Opaque | Mode::Mask);
        let mut mesh = scenery::decode(&mut bytes, b.vertices, b.indices, fixed).unwrap_or_else(|e| panic!("{} 贴图 {}：{e}", props.name, b.texture));
        if b.mode == Mode::Water {
            mesh.generate_tangents().expect("水面缺少有效 UV 或法线");
            let mut water = b.water.clone().unwrap_or_else(|| panic!("{} 贴图 {} 的水面缺少水材质参数，请重新转换地图", props.name, b.texture));
            water.texture = b.texture;
            commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), water, NotShadowCaster));
            continue;
        }
        let cutoff = b.cutoff.unwrap_or(DEFAULT_CUTOFF);
        let transparent = matches!(b.mode, Mode::Blend | Mode::Waterfall);
        sight.include(&mesh, b, look);
        if fixed { sources.static_mesh(b, &mesh); }
        let static_prop = batch_static && b.gate.is_none() && b.moving_gate.is_none() && !transparent;
        if b.mode == Mode::Mask && matches!(look.lighting, -1. | -2.) {
            // 同一个树冠图集被多个材质复用。前向、深度与阴影均要读各自的裁切阈值。
            let mat = crowns.entry((b.texture, cutoff.to_bits())).or_insert_with(|| {
                let diffuse = sources.texture(Stage::Prop, b.texture, Some(cutoff));
                let coverage = sources.coverage(Stage::Prop, look.coverage, b.texture, &diffuse);
                foliage.add(Grass::crown(diffuse, props.light.clone(), coverage, look.lighting, cutoff))
            });
            if static_prop {
                crown_batches.insert(mesh, mat);
            } else {
                commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), MeshMaterial3d(mat.clone())));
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
            surface_batches.insert(mesh, mat);
            continue;
        }
        let mut prop = commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), MeshMaterial3d(mat.clone())));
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
    assert!(bytes.is_empty(), "{} 地物数据多出 {} 字节", props.name, bytes.len());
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
                for (_, material) in $assets.iter_mut() {
                    material$(.$base)?.roof_grid = roof.grid;
                    material$(.$base)?.roof = roof.image.clone();
                }
            } else if roof.image.is_some() {
                for event in $added.read() {
                    if let AssetEvent::Added { id } = *event
                        && let Some(mut material) = $assets.get_mut(id)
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

/// 将同一份积雪量写入地物与植被。透明特效和角色不挂雪。
#[cfg(feature = "ground-weather")]
pub fn scenery_snow(surfaces: &mut Assets<Surface>, foliage: &mut Assets<Grass>, cover: f32, mask: &Handle<Image>) {
    let surfaces_to_update: Vec<_> = surfaces.iter()
        .filter(|(_, material)| material.snow.w > 0. && material.snow.x != cover)
        .map(|(id, _)| id).collect();
    for id in surfaces_to_update {
        let mut material = surfaces.get_mut(id).unwrap();
        material.snow.x = cover;
        material.snow_mask = Some(mask.clone());
    }
    let plants_to_update: Vec<_> = foliage.iter()
        .filter(|(_, material)| material.snow.x != cover)
        .map(|(id, _)| id).collect();
    for id in plants_to_update {
        let mut material = foliage.get_mut(id).unwrap();
        material.snow.x = cover;
        material.snow_mask = Some(mask.clone());
    }
}

struct StaticBatches<M: Material> {
    pending: Vec<(Mesh, Handle<M>, Option<Aabb>)>,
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
    fn insert(&mut self, mesh: Mesh, material: &Handle<M>) {
        #[cfg(not(target_arch = "wasm32"))]
        self.insert_in_cell(mesh, material, 80., 64.);
        #[cfg(target_arch = "wasm32")]
        self.insert_nearby(mesh, material);
    }

    // 已解码的同材质静态网格只合并提交，原三角面、索引、颜色和两套 UV 保持不变。
    // 检查相邻格子，避免格线把近邻拆成两次绘制。包围盒仍限制可见性和索引宽度。
    #[cfg(target_arch = "wasm32")]
    fn insert_nearby(&mut self, mesh: Mesh, material: &Handle<M>) {
        let bounds = mesh.get_aabb();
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
                        if size.max_element() > 80. || batch.count_vertices() + mesh.count_vertices() > u16::MAX as usize {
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
                batch.merge(&mesh).expect("同布局的静态地物网格合并失败");
                *extent = Some(bounds);
                self.merged += 1;
                return;
            }
            self.nearby.entry((material.id(), cell)).or_default().push(self.pending.len());
        }
        self.pending.push((mesh, material.clone(), bounds));
    }

    fn insert_in_cell(&mut self, mesh: Mesh, material: &Handle<M>, cell_width: f32, max_span: f32) {
        let bounds = mesh.get_aabb();
        if let Some(bounds) = bounds.filter(|b| (b.half_extents * 2.).max_element() <= max_span) {
            let cell = (Vec2::new(bounds.center.x, bounds.center.z) / cell_width).floor().as_ivec2();
            let key = (material.id(), cell);
            if let Some(&index) = self.cells.get(&key) {
                let (batch, _, extent) = &mut self.pending[index];
                let old = extent.unwrap();
                let min = old.min().min(bounds.min());
                let max = old.max().max(bounds.max());
                // 限制合批后的裁剪盒和索引宽度。合并的是已解码网格，法线、UV、颜色和绕序均沿用原值。
                if (max - min).max_element() <= max_span && batch.count_vertices() + mesh.count_vertices() <= u16::MAX as usize {
                    batch.merge(&mesh).expect("同布局的静态地物网格合并失败");
                    *extent = Some(Aabb::from_min_max(min.into(), max.into()));
                    self.merged += 1;
                    return;
                }
            }
            self.cells.insert(key, self.pending.len());
        }
        self.pending.push((mesh, material.clone(), bounds));
    }

    fn spawn(self, commands: &mut Commands, meshes: &mut Assets<Mesh>) {
        for (mesh, material, _) in self.pending {
            commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), MeshMaterial3d(material)));
        }
    }
}

/// 植被清单里的一丛草。
#[derive(Clone, Copy, Debug)]
pub struct GrassPatch {
    pub texture: u32,
    /// 每丛九个小端浮点。
    pub count: usize,
    pub billboard: bool,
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
    assert_eq!(raw.len(), patches.iter().map(|b| b.count * 36).sum::<usize>(), "植被数量与清单不符");
    let mut floats = raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()));
    let mut palette = HashMap::new();
    let mut merged = StaticBatches::default();
    let range = VisibilityRange { start_margin: 0.0..0.0, end_margin: distance..distance, use_aabb: true };
    for patch in patches {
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
        let stems = (0..patch.count).map(|_| std::array::from_fn(|_| floats.next().unwrap()));
        let mesh = grass::mesh(stems, min, size, shape, &elevation);
        if patch.billboard {
            commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), MeshMaterial3d(mat.clone()), range.clone(), NotShadowCaster));
        } else {
            // 小簇共用一次提交。空间范围比地物窄，保留草的细粒度剔除与切档。
            merged.insert_in_cell(mesh, mat, 36., 36.);
        }
    }
    if merged.merged > 0 {
        info!("草簇合批 {} → {} 批", merged.pending.len() + merged.merged, merged.pending.len());
    }
    for (mesh, mat, _) in merged.pending {
        commands.spawn((Landscape, Mesh3d(meshes.add(mesh)), MeshMaterial3d(mat), range.clone()));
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
        textures: Vec<(Stage, u32, Option<u32>)>,
        masks: Vec<(Stage, u32)>,
    }

    impl Sources for Counting {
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
        batches.insert(original, &first);
        batches.insert(adjacent, &first);
        batches.insert(make_mesh(8.), &other);
        batches.insert(make_mesh(72.), &first);
        assert_eq!(batches.pending.len(), 3);
        assert_eq!(batches.merged, 1);
        let (combined, _, _) = &batches.pending[0];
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
}
