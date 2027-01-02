//! 主相机驱动的网格、投影和远处角色姿态分档。镜面反射沿用主视图网格。
mod geometry;
mod reduce;
mod instances;
pub use instances::TopologyInstances;
mod residency;

use crate::{
    environment::SceneSun,
    gate_anim::{Gate, MovingGate},
    grass::Grass,
    scene::{ExtendedTerrain, Landscape, TerrainMaterial},
    surface::Surface,
    view::MainCamera,
};
use bevy::{
    asset::{AsAssetId, AssetEventSystems},
    camera::{
        primitives::{Aabb, MeshAabb},
        visibility::{DynamicSkinnedMeshBounds, NoAutoAabb, RenderLayers, ViewVisibility, VisibilityRange, VisibilitySystems},
    },
    light::{DirectionalLight, NotShadowCaster},
    mesh::skinning::{entity_aabb_from_skinned_mesh_bounds, SkinnedMesh, SkinnedMeshInverseBindposes},
    prelude::*,
    transform::TransformSystems,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

/// 世界使用第 0 层，水面与试装沿用各自图层，投影专用网格只给太阳看。
const SHADOW_LAYER: usize = 31;
pub struct LodPlugin;

/// 角色的刚性分件也按角色档位切换，蒙皮分件可直接通过骨架识别。
#[derive(Component)]
pub struct ActorMesh;

/// 远处角色的稳定采样编号。只标记参与分档的模型，独立预览和本地角色可保持原始网格。
#[derive(Component)]
pub struct RemoteActor(pub u64);

/// 等待分件和描边实体创建完成后一起登记，保证两遍绘制使用同一套几何。
pub fn tag_actor(cmd: &mut Commands, root: Entity, id: u64) {
    cmd.entity(root).insert(RemoteActor(id));
    cmd.queue(move |world: &mut World| {
        let mut query = world.query::<&Children>();
        let parts: Vec<_> = query.query(world).iter_descendants(root).filter(|id| world.get::<Mesh3d>(*id).is_some()).collect();
        for part in parts {
            world.entity_mut(part).insert(ActorMesh);
        }
    });
}

impl Plugin for LodPlugin {
    fn build(&self, app: &mut App) {
        instances::install(app);
        app.init_resource::<residency::LastViews>()
            .init_resource::<crate::scenery::pages::Streaming>()
            .add_systems(PostUpdate, residency::update.before(prepare).before(TransformSystems::Propagate)
            .before(AssetEventSystems));
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var("BEVY_MMO_LOD").as_deref() == Ok("0") {
            return;
        }
        app.init_resource::<LodView>()
            .add_systems(PreUpdate, read_view)
            .add_systems(PostUpdate, (update_actor_bounds, copy_actor_bounds).chain().in_set(VisibilitySystems::CalculateBounds)
                .after(AssetEventSystems))
            .add_systems(PostUpdate, (sun, prepare, switch).chain().before(TransformSystems::Propagate).before(AssetEventSystems)
                .run_if(any_with_component::<MainCamera>));
    }
}

#[derive(Resource, Default)]
pub struct LodView {
    camera: Option<(Vec3, f32)>,
    frame: u32,
    compact: bool,
}

fn read_view(mut view: ResMut<LodView>, camera: Query<(&Transform, &Projection), With<MainCamera>>,
             compact: Option<Res<CompactVegetation>>) {
    view.camera = camera.single().ok().map(|(t, p)| (t.translation, scale(p)));
    view.compact = compact.is_some();
    view.frame = view.frame.wrapping_add(1);
}

fn scale(projection: &Projection) -> f32 {
    match projection {
        Projection::Perspective(p) => (p.fov * 0.5).tan() / (0.78_f32 * 0.5).tan(),
        _ => 0.,
    }
}

impl LodView {
    /// 分散不同角色的采样时刻，保持骑手和坐骑同步。角色根节点、计时和战斗每帧更新。
    pub fn sample(&self, time: &Time, position: Vec3, id: u64) -> bool {
        let Some((eye, scale)) = self.camera else { return true };
        let distance = eye.distance(position) * scale;
        let hz = if distance >= 52. {
            12.
        } else if distance >= 26. {
            24.
        } else {
            return true;
        };
        let stagger = (id.wrapping_mul(2654435761) & 255) as u32;
        if self.compact && distance >= 42. && time.delta_secs() >= 1. / 16. {
            // 慢到每帧都越过动画采样时钟时，按实体编号错开骨骼更新。
            // 骑手、坐骑和变身共用编号，移动根节点和战斗时钟仍逐帧处理。
            return self.frame.is_multiple_of(2) == stagger.is_multiple_of(2);
        }
        let phase = f64::from(stagger) / 256.;
        let now = time.elapsed_secs_f64() * hz + phase;
        now.floor() != (now - time.delta_secs_f64() * hz).floor()
    }
}

fn sun(mut commands: Commands, lights: Query<(Entity, Option<&RenderLayers>), Added<SceneSun>>) {
    for (id, layers) in &lights {
        commands.entity(id).insert(layers.cloned().unwrap_or_default().with(SHADOW_LAYER));
    }
}

/// 在创建场景前按设备能力选择。低档共用地形、草簇、树冠和远处骨骼策略，与图形后端无关。
#[derive(Resource)]
pub struct CompactVegetation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Ground,
    CompactGround,
    Prop,
    Crown,
    CompactCrown,
    Grass,
    CompactGrass,
    Actor,
}

impl Kind {
    fn ranges(self, under_load: bool) -> [f32; 2] {
        if matches!(self, Self::Grass | Self::CompactGrass) && under_load {
            // 压力下提前抽稀，但保留脚边完整草簇及原可见距离。
            return [8., 18.];
        }
        match self {
            Self::CompactGround => [22., 50.],
            Self::CompactGrass => [13., 30.],
            Self::Ground => [42., 92.],
            Self::Prop => [38., 85.],
            Self::Crown => [32., 76.],
            Self::CompactCrown => [20., 48.],
            Self::Grass => [24., 54.],
            Self::Actor => [26., 52.],
        }
    }
}

fn mesh_bytes(mesh: &Mesh) -> usize {
    mesh.get_vertex_buffer_size() + mesh.get_index_buffer_bytes().map_or(0, <[u8]>::len)
}

const LOD_UPLOAD_BYTES: usize = 1024 * 1024;

struct Levels {
    kind: Kind,
    mesh: [Handle<Mesh>; 3],
    pending: Mutex<[Option<Mesh>; 2]>,
    center: Vec3,
    half: Vec3,
}

impl Levels {
    // 各档位只在实际选中时才提交给渲染世界，已上传的版本保留供切回。
    fn select(&self, tier: usize, meshes: &mut Assets<Mesh>, uploaded: &mut usize) -> &Handle<Mesh> {
        let handle = &self.mesh[tier];
        if tier != 0 && *handle != self.mesh[0] {
            let slot = usize::from(*handle != self.mesh[1]);
            if let Some(mesh) = self.pending.lock().unwrap()[slot].take() {
                *uploaded += mesh_bytes(&mesh);
                meshes.insert(handle, mesh).expect("LOD 网格的保留句柄失效");
            }
        }
        handle
    }

    fn bounds(&self) -> Aabb {
        Aabb { center: self.center.into(), half_extents: self.half.into() }
    }
}

#[derive(Component)]
struct Detail {
    levels: Arc<Levels>,
    tier: usize,
    shadow: usize,
    proxy: Option<Entity>,
    casts: bool,
    static_view: u64,
}

// 角色边界总是由原网格计算。当前 Mesh3d 可能已经切换到另一档。
impl AsAssetId for Detail {
    type Asset = Mesh;
    fn as_asset_id(&self) -> AssetId<Mesh> { self.levels.mesh[0].id() }
}

#[derive(Default)]
struct StaticView {
    camera: Option<(Vec3, f32, bool, bool)>,
    revision: u64,
}

#[derive(Component)]
struct LodActorBounds;

#[derive(Component)]
struct InheritActorBounds;

#[derive(Component)]
struct PairedOutline(Entity);

type Materials<'a> = (
    Option<&'a MeshMaterial3d<TerrainMaterial>>,
    Option<&'a MeshMaterial3d<ExtendedTerrain>>,
    Option<&'a MeshMaterial3d<Grass>>,
    Option<&'a MeshMaterial3d<Surface>>,
    Option<&'a MeshMaterial3d<crate::toon::Toon>>,
    Option<&'a MeshMaterial3d<crate::toon::Outline>>,
    Option<&'a MeshMaterial3d<crate::layers::LayeredTerrain>>,
);

enum DetailSource {
    Cached(Arc<Levels>),
    Build(usize),
}

fn prepare(
    mut commands: Commands,
    compact: Option<Res<CompactVegetation>>,
    resident: Option<Res<residency::LastViews>>,
    chunks: Query<&crate::scene::LandscapeChunk>,
    actor_lods: Query<&crate::skin::ActorLod>,
    meshes: Res<Assets<Mesh>>,
    mut shared: Local<HashMap<(Kind, AssetId<Mesh>), Weak<Levels>>>,
    parents: Query<&ChildOf>,
    added: Query<
        (Entity, &Mesh3d, Has<Landscape>, Has<SkinnedMesh>, Has<DynamicSkinnedMeshBounds>, Has<VisibilityRange>, Has<NotShadowCaster>, Has<ActorMesh>, Materials),
        (Added<Mesh3d>, Or<(With<Landscape>, With<SkinnedMesh>, With<ActorMesh>)>, Without<Gate>, Without<MovingGate>, Without<RenderLayers>),
    >,
) {
    if added.is_empty() {
        return;
    }
    shared.retain(|_, entry| entry.strong_count() > 0);
    let mut jobs = Vec::new();
    let mut mesh_jobs = HashMap::new();
    let mut outlines = HashMap::new();
    let mut pending = Vec::new();
    for (id, mesh, landscape, skin, dynamic_bounds, range, unlit, actor, (ground, extended, grass, surface, toon, outline, layered)) in &added {
        // 同一网格的描边不投影，本体却可能先被阴影相机看见。
        // 两者分别读上一帧可见性会错开切档。让配对描边直接跟随本体。
        if actor && outline.is_some() && unlit
            && let Ok(parent) = parents.get(id)
            && let Ok((body, source, false, _, _, _, _, true, (_, _, _, _, Some(_), _, _))) = added.get(parent.parent())
            && mesh == source && !outlines.contains_key(&body)
        {
            outlines.insert(body, id);
            continue;
        }
        let kind = if landscape {
            if ground.is_some() || extended.is_some() || layered.is_some()
                || chunks.get(id).is_ok_and(|c| c.is_baked_terrain()) {
                if compact.is_some() { Kind::CompactGround } else { Kind::Ground }
            } else if grass.is_some() {
                // 公告板由草丛材质绘制，但不能参与草簇抽稀。
                if range && unlit {
                    continue;
                }
                match (range, compact.is_some()) {
                    (true, true) => Kind::CompactGrass,
                    (true, false) => Kind::Grass,
                    (false, true) => Kind::CompactCrown,
                    (false, false) => Kind::Crown,
                }
            } else if surface.is_some() && !unlit {
                Kind::Prop
            } else {
                continue;
            }
        } else if surface.is_some() || (actor && (toon.is_some() || outline.is_some())) {
            Kind::Actor
        } else {
            continue;
        };
        let key = (kind, mesh.id());
        let source = if let Some(levels) = shared.get(&key).and_then(Weak::upgrade) {
            DetailSource::Cached(levels)
        } else if let Some(&index) = mesh_jobs.get(&key) {
            DetailSource::Build(index)
        } else {
            let Some(original) = meshes.get(mesh.id()) else { continue };
            let index = jobs.len();
            jobs.push((&mesh.0, kind, original, chunks.get(id).ok(), actor_lods.get(id).ok()));
            mesh_jobs.insert(key, index);
            DetailSource::Build(index)
        };
        pending.push((id, skin, dynamic_bounds, unlit, source));
    }
    let results = geometry::map_jobs(&jobs, |&(_, kind, original, chunk, actor_lod)| {
        let bounds = original.get_aabb()?;
        let pages = || &resident.as_ref().expect("分区缺少驻留管理器").pages;
        // 后到的平移实例可能只复用了已上传的原型，首批没有简化档或分档缓存已释放。
        // 只临时恢复分档所需的源数据，近档沿用同一 GPU 网格。
        let rebuilt;
        let original = if let Some(chunk) = chunk
            && let Err(bevy::mesh::MeshAccessError::ExtractedToRenderWorld) = original.try_indices_option()
        {
            rebuilt = chunk.rebuild_with(pages());
            &rebuilt
        } else {
            original
        };
        let baked = chunk.and_then(|chunk| {
            chunk.baked_levels(original, pages(), kind == Kind::CompactCrown)
                .unwrap_or_else(|e| panic!("静态网格 LOD1 错误 {e}"))
        });
        let baked = baked.or_else(|| actor_lod.map(|lod| {
            lod.indices(original.count_vertices(), original.indices().map_or(0, |i|i.len()))
                .unwrap_or_else(|e| panic!("角色网格分档错误 {e}"))
        }));
        let levels = if let Some(ids) = baked {
            ids.map(|ids| geometry::indexed(original, ids))
        } else {
            geometry::levels(original, kind, 2. * bounds.half_extents.max_element())
        };
        levels.iter().any(Option::is_some).then_some((bounds, levels))
    });
    let built: Vec<_> = jobs.into_iter().zip(results).map(|((mesh, kind, _, chunk, _), result)| {
        result.map(|(bounds, [mid, far])| {
            let medium = mid.as_ref().map_or_else(|| mesh.clone(), |_| meshes.reserve_handle());
            let distant = far.as_ref().map_or_else(|| medium.clone(), |_| meshes.reserve_handle());
            let levels = Arc::new(Levels {
                kind,
                mesh: [mesh.clone(), medium, distant],
                pending: Mutex::new([mid, far]),
                center: bounds.center.into(),
                half: bounds.half_extents.into(),
            });
            // 非平移实例的源网格由分区独占。不要留下弱引用，合批时可以原位替换各档强句柄。
            if chunk.is_none_or(|chunk| chunk.topology().is_none()) {
                shared.insert((kind, mesh.id()), Arc::downgrade(&levels));
            }
            levels
        })
    }).collect();
    for (id, skin, dynamic_bounds, unlit, source) in pending {
        let levels = match source {
            DetailSource::Cached(levels) => levels,
            DetailSource::Build(index) => {
                let Some(levels) = &built[index] else { continue };
                levels.clone()
            }
        };
        // 细节档共用原始边界，低模上传后不再依赖主世界的顶点资产。
        commands.entity(id).insert((levels.bounds(), NoAutoAabb));
        if let Some(&edge) = outlines.get(&id) {
            commands.entity(id).insert(PairedOutline(edge));
            commands.entity(edge).remove::<DynamicSkinnedMeshBounds>().insert((levels.bounds(), NoAutoAabb, InheritActorBounds));
        }
        if skin && dynamic_bounds {
            commands.entity(id).remove::<DynamicSkinnedMeshBounds>().insert(LodActorBounds);
        }
        commands.entity(id).insert(Detail { levels, tier: 0, shadow: 0, proxy: None, casts: !unlit, static_view: 0 });
    }
}

// 两个方向分别留出 8% 回差，走近和瞬移都可直接跨越两档。
fn tier(old: usize, distance_squared: f32, ranges: [f32; 2]) -> usize {
    let mut i = old;
    while i < 2 && distance_squared > (ranges[i] * 1.08).powi(2) {
        i += 1;
    }
    while i > 0 && distance_squared < (ranges[i - 1] * 0.92).powi(2) {
        i -= 1;
    }
    i
}

fn switch(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    transforms: bevy::transform::helper::TransformHelper,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    sun: Query<&DirectionalLight, With<SceneSun>>,
    effect_level: Option<Res<crate::post::EffectLevel>>,
    mut view: Local<StaticView>,
    mut objects: Query<(Entity, &GlobalTransform, &mut Mesh3d, &mut Detail, Materials, Option<&PairedOutline>, Option<&VisibilityRange>, Option<&SkinnedMesh>, Option<&ViewVisibility>, Option<&crate::scene::LandscapeChunk>)>,
    mut proxies: Query<(&mut Mesh3d, Option<&ViewVisibility>), Without<Detail>>,
) {
    let eye = camera.0.translation;
    let scale_squared = scale(camera.1).powi(2);
    let shadows = sun.iter().any(|light| light.shadow_maps_enabled);
    let under_load = effect_level.is_some_and(|level| *level != crate::post::EffectLevel::default());
    let current = Some((eye, scale_squared, shadows, under_load));
    let mut uploaded = 0;
    if view.camera != current {
        view.camera = current;
        view.revision += 1;
    }
    for (id, transform, mut mesh, mut detail, mats, outline, range, skin, visibility, chunk) in &mut objects {
        let kind = detail.levels.kind;
        if kind != Kind::Actor && detail.static_view == view.revision {
            continue;
        }
        // 这里处于本帧剔除之前。沿用上帧主视图、倒影和投影的可见性，避免为整个地图
        // 上传无人看到的网格。刚进入视野时保留已有网格，下一帧切换到计算出的档位。
        let was_visible = visibility.is_none_or(|v| v.get()) || detail.proxy.is_some_and(|id| {
            proxies.get(id).is_ok_and(|(_, v)| v.is_none_or(|v| v.get()))
        });
        if !was_visible && detail.tier == 0 && detail.shadow == 0 && detail.proxy.is_none() {
            continue;
        }
        let levels = &detail.levels;
        let distance_squared = if kind == Kind::Actor {
            // 新角色在本帧的层级传播之前还没有有效的世界坐标。只在创建时沿父链求一次。
            let position = if detail.is_added() {
                let Ok(current) = transforms.compute_global_transform(id) else { continue };
                current.translation()
            } else {
                transform.translation()
            };
            eye.distance_squared(position)
        } else {
            let center = chunk.map_or(levels.center, |c| Vec3::from(c.bounds.center));
            ((eye - center).abs() - levels.half).max(Vec3::ZERO).length_squared()
        };
        let ranges = kind.ranges(under_load);
        let visual_distance_squared = if matches!(kind, Kind::Grass | Kind::CompactGrass) && under_load {
            // 超广角也不会把实际离相机八米内的草切到稀疏档。
            distance_squared * scale_squared.min(1.)
        } else {
            distance_squared * scale_squared
        };
        let visual = tier(detail.tier, visual_distance_squared, ranges);
        let independent_shadow = shadows && detail.casts;
        let shadow = if independent_shadow {
            tier(detail.shadow, distance_squared, [ranges[0] * 0.60, ranges[1] * 0.60])
        } else {
            0
        };
        let (visual, shadow) = if was_visible {
            (visual, shadow)
        } else if !independent_shadow && detail.proxy.is_some() {
            (detail.tier.min(visual), 0)
        } else if visual < detail.tier || shadow < detail.shadow {
            // 相机传送到物件旁时，立即恢复原网格和原投影，避免近景露出旧远景档。
            (0, 0)
        } else {
            continue;
        };
        let separate = independent_shadow && levels.mesh[visual] != levels.mesh[shadow];
        // 近景恢复、角色、已上传的档位和阴影关闭不等待预算。延期时沿用较精细的网格，
        // 不更新视图版本，下一帧即使相机没动也会重试。主网格和投影始终成对切换。
        if uploaded >= LOD_UPLOAD_BYTES && chunk.is_some() && kind != Kind::Actor
            && visual >= detail.tier && shadow >= detail.shadow
            && (visual != detail.tier || shadow != detail.shadow)
        {
            let pending = levels.pending.lock().unwrap();
            let needs = |tier: usize| levels.mesh[tier] != levels.mesh[0]
                && pending[usize::from(levels.mesh[tier] != levels.mesh[1])].is_some();
            if needs(visual) || (separate && needs(shadow)) { continue; }
        }
        if was_visible && kind != Kind::Actor {
            detail.static_view = view.revision;
        }
        if visual == detail.tier && shadow == detail.shadow && separate == detail.proxy.is_some() {
            continue;
        }
        let levels = &detail.levels;
        let selected = levels.select(visual, &mut meshes, &mut uploaded);
        if mesh.0 != *selected {
            mesh.0 = selected.clone();
            if let Some(edge) = outline && let Ok((mut outline_mesh, _)) = proxies.get_mut(edge.0) {
                outline_mesh.0 = selected.clone();
            }
        }
        // 两个通道同档时直接复用实体。不同档时只保留一个投影，避免双重阴影。
        if !separate {
            if let Some(proxy) = detail.proxy.take() {
                commands.entity(proxy).despawn();
                commands.entity(id).remove::<NotShadowCaster>();
            }
        } else {
            let caster = levels.select(shadow, &mut meshes, &mut uploaded);
            if let Some(proxy) = detail.proxy {
                if let Ok((mut mesh, _)) = proxies.get_mut(proxy) {
                    mesh.set_if_neq(Mesh3d(caster.clone()));
                }
            } else {
                let mut proxy = commands.spawn((ChildOf(id), Mesh3d(caster.clone()), RenderLayers::layer(SHADOW_LAYER)));
                if let Some(m) = mats.0 {
                    proxy.insert(m.clone());
                }
                if let Some(m) = mats.1 {
                    proxy.insert(m.clone());
                }
                if let Some(m) = mats.2 {
                    proxy.insert(m.clone());
                }
                if let Some(m) = mats.3 {
                    proxy.insert(m.clone());
                }
                if let Some(m) = mats.4 {
                    proxy.insert(m.clone());
                }
                if let Some(m) = mats.5 {
                    proxy.insert(m.clone());
                }
                if let Some(m) = mats.6 { proxy.insert(m.clone()); }
                proxy.insert((levels.bounds(), NoAutoAabb));
                if let Some(range) = range {
                    proxy.insert(range.clone());
                }
                if let Some(skin) = skin {
                    proxy.insert((skin.clone(), InheritActorBounds));
                }
                detail.proxy = Some(proxy.id());
                commands.entity(id).insert(NotShadowCaster);
            }
        }
        debug!("LOD {kind:?} {id:?} 画面 {}→{visual}，投影 {}→{shadow}，独立投影 {separate}", detail.tier, detail.shadow);
        detail.tier = visual;
        detail.shadow = shadow;
    }
}

// 按原网格的关节边界计算一次。投影实体在原网格下使用单位变换，局部边界可以直接共用。
fn update_actor_bounds(
    meshes: Res<Assets<Mesh>>,
    inverse_bindposes: Res<Assets<SkinnedMeshInverseBindposes>>,
    joints: Query<&GlobalTransform>,
    changed_joints: Query<(), Changed<GlobalTransform>>,
    changed_assets: Query<(), Or<(AssetChanged<Detail>, AssetChanged<SkinnedMesh>)>>,
    mut actors: Query<(Entity, &Detail, Ref<LodActorBounds>, Ref<SkinnedMesh>, Ref<GlobalTransform>, &mut Aabb)>,
) {
    let assets_changed = meshes.is_changed() || inverse_bindposes.is_changed();
    actors.par_iter_mut().for_each(|(id, detail, marker, skin, transform, mut bounds)| {
        // 地形流入、其他角色切档不影响此角色的原网格和绑定姿态。
        if !marker.is_added() && !skin.is_changed() && !transform.is_changed()
            && !(assets_changed && changed_assets.contains(id))
            && !skin.joints.iter().any(|joint| changed_joints.contains(*joint)) {
            return;
        }
        let Some(mesh) = meshes.get(&detail.levels.mesh[0]) else { return; };
        let Some(poses) = inverse_bindposes.get(&skin.inverse_bindposes) else { return; };
        if let Ok(current) = entity_aabb_from_skinned_mesh_bounds(&joints, mesh, &skin, poses, Some(&transform)) {
            bounds.set_if_neq(current.into());
        }
    });
}

fn copy_actor_bounds(
    actors: Query<Ref<Aabb>, With<Detail>>,
    mut followers: Query<(Ref<ChildOf>, &mut Aabb), (With<InheritActorBounds>, Without<Detail>)>,
) {
    for (parent, mut bounds) in &mut followers {
        if let Ok(source) = actors.get(parent.parent())
            && (source.is_changed() || bounds.is_added() || parent.is_changed()) {
            bounds.set_if_neq(*source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grass::{self, Shape};
    use std::time::Duration;

    #[test]
    fn grass_load_reduction_keeps_near_grass_and_other_mesh_ranges() {
        assert_eq!(Kind::Ground.ranges(false), [42., 92.]);
        assert_eq!(Kind::CompactGround.ranges(false), [22., 50.]);
        assert_eq!(Kind::Grass.ranges(false), [24., 54.]);
        assert_eq!(Kind::CompactGrass.ranges(false), [13., 30.]);
        assert_eq!(Kind::CompactCrown.ranges(false), [20., 48.]);
        assert_eq!(Kind::Crown.ranges(false), [32., 76.]);
        let normal = Kind::Grass.ranges(false);
        let reduced = Kind::Grass.ranges(true);
        assert_eq!(tier(2, 7_f32.powi(2), reduced), 0);
        assert_eq!(tier(0, 22_f32.powi(2), reduced), 2);
        assert!(tier(2, 22_f32.powi(2), normal) < 2);
        for kind in [Kind::Ground, Kind::CompactGround, Kind::Prop, Kind::Crown, Kind::CompactCrown, Kind::Actor] {
            assert_eq!(kind.ranges(true), kind.ranges(false));
        }
    }

    #[test]
    fn only_selected_levels_enter_mesh_assets() {
        let mut meshes = Assets::<Mesh>::default();
        let medium = meshes.reserve_handle();
        let far = meshes.reserve_handle();
        let new_mesh = || Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0f32; 3]; 3])
            .with_inserted_indices(bevy::mesh::Indices::U16(vec![0,1,2]));
        let mut uploaded = 0;
        let levels = Levels {
            kind: Kind::Ground,
            mesh: [meshes.add(new_mesh()), medium.clone(), far.clone()],
            pending: Mutex::new([Some(new_mesh()), Some(new_mesh())]),
            center: Vec3::ZERO,
            half: Vec3::ONE,
        };
        assert_eq!(meshes.len(), 1);
        assert_eq!(*levels.select(2, &mut meshes, &mut uploaded), far);
        assert_eq!(uploaded, 42);
        assert!(meshes.get(&medium).is_none());
        assert_eq!(meshes.len(), 2);
        assert_eq!(*levels.select(1, &mut meshes, &mut uploaded), medium);
        levels.select(2, &mut meshes, &mut uploaded);
        assert_eq!(uploaded, 84);
        assert_eq!(meshes.len(), 3);
    }

    #[test]
    fn offscreen_levels_are_not_uploaded_and_teleport_restores_full_mesh() {
        use bevy::camera::visibility::SetViewVisibility;
        use bevy::mesh::PrimitiveTopology;

        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(PostUpdate, switch);
        let world = app.world_mut();
        let camera = world.spawn((MainCamera, Transform::from_xyz(100., 0., 0.),
            Projection::Perspective(PerspectiveProjection { fov: 0.78, ..default() }))).id();
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let full = meshes.add(Mesh::new(PrimitiveTopology::TriangleList, default()));
        let far = meshes.reserve_handle();
        let levels = Arc::new(Levels {
            kind: Kind::Prop,
            mesh: [full.clone(), full.clone(), far.clone()],
            pending: Mutex::new([None, Some(Mesh::new(PrimitiveTopology::TriangleList, default()))]),
            center: Vec3::ZERO,
            half: Vec3::ONE,
        });
        let object = world.spawn((
            Mesh3d(full.clone()),
            ViewVisibility::HIDDEN,
            Detail { levels, tier: 0, shadow: 0, proxy: None, casts: false, static_view: 0 },
        )).id();

        app.update();
        assert!(app.world().resource::<Assets<Mesh>>().get(&far).is_none());
        app.world_mut().get_mut::<ViewVisibility>(object).unwrap().set_visible();
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(object).unwrap().0, far);

        let world = app.world_mut();
        *world.get_mut::<ViewVisibility>(object).unwrap() = ViewVisibility::HIDDEN;
        world.get_mut::<Transform>(camera).unwrap().translation = Vec3::X * 3.;
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(object).unwrap().0, full);
    }

    #[test]
    fn independent_shadow_tracks_the_light_switch() {
        use bevy::mesh::PrimitiveTopology;

        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(PostUpdate, switch);
        let world = app.world_mut();
        world.spawn((MainCamera, Transform::from_xyz(31., 0., 0.), Projection::Perspective(PerspectiveProjection { fov: 0.78, ..default() })));
        let light = world.spawn((SceneSun, DirectionalLight { shadow_maps_enabled: true, ..default() })).id();
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let full = meshes.add(Mesh::new(PrimitiveTopology::TriangleList, default()));
        let medium = meshes.reserve_handle();
        let levels = Arc::new(Levels {
            kind: Kind::Prop,
            mesh: [full.clone(), medium.clone(), medium.clone()],
            pending: Mutex::new([Some(Mesh::new(PrimitiveTopology::TriangleList, default())), None]),
            center: Vec3::ZERO,
            half: Vec3::ONE,
        });
        let object = world.spawn((
            Mesh3d(full.clone()), ViewVisibility::VISIBLE,
            Detail { levels, tier: 0, shadow: 0, proxy: None, casts: true, static_view: 0 },
        )).id();

        for enabled in [true, false, true] {
            app.world_mut().get_mut::<DirectionalLight>(light).unwrap().shadow_maps_enabled = enabled;
            app.update();
            let world = app.world();
            let detail = world.get::<Detail>(object).unwrap();
            assert_eq!(world.get::<Mesh3d>(object).unwrap().0, full);
            assert_eq!(detail.proxy.is_some(), enabled);
            assert_eq!(world.get::<NotShadowCaster>(object).is_some(), enabled);
            if let Some(proxy) = detail.proxy {
                assert_eq!(world.get::<Mesh3d>(proxy).unwrap().0, medium);
            }
        }
    }

    #[test]
    fn transitions_do_not_oscillate() {
        assert_eq!(tier(0, 41. * 41., [40., 80.]), 0);
        assert_eq!(tier(1, 39. * 39., [40., 80.]), 1);
        assert_eq!(tier(2, 3. * 3., [40., 80.]), 0);
        assert_eq!(tier(0, 95. * 95., [40., 80.]), 2);
    }

    #[test]
    fn pose_intervals_preserve_time() {
        let view = LodView { camera: Some((Vec3::ZERO, 1.)), ..default() };
        let mut time = Time::<()>::default();
        let mut updates = [0; 3];
        for _ in 0..60 {
            time.advance_by(Duration::from_secs_f64(1. / 60.));
            for (n, d) in [5., 32., 60.].into_iter().enumerate() {
                updates[n] += u32::from(view.sample(&time, Vec3::X * d, 13));
            }
        }
        assert_eq!(updates, [60, 24, 12]);
    }

    #[test]
    fn rigid_avatar_parts_receive_actor_levels() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(PostUpdate, prepare);
        let world = app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().subdivisions(15).build());
        let other = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().subdivisions(13).build());
        let shared_part = world.spawn((ActorMesh, Mesh3d(mesh.clone()), MeshMaterial3d::<Surface>::default())).id();
        let part = world.spawn((ActorMesh, Mesh3d(mesh), MeshMaterial3d::<Surface>::default())).id();
        let other_part = world.spawn((ActorMesh, Mesh3d(other), MeshMaterial3d::<Surface>::default())).id();
        app.update();
        let detail = app.world().get::<Detail>(part).expect("刚性角色分件没有接入 LOD");
        assert_eq!(detail.levels.kind, Kind::Actor);
        assert_ne!(detail.levels.mesh[0], detail.levels.mesh[2]);
        let shared = app.world().get::<Detail>(shared_part).unwrap();
        let other = app.world().get::<Detail>(other_part).unwrap();
        assert!(Arc::ptr_eq(&detail.levels, &shared.levels));
        assert!(!Arc::ptr_eq(&detail.levels, &other.levels));
    }

    #[test]
    fn toon_outline_uses_same_levels_only_for_registered_actors() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(PostUpdate, (prepare, switch).chain());
        let world = app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().subdivisions(15).build());
        let camera = world.spawn((MainCamera, Transform::default(), Projection::Perspective(PerspectiveProjection { fov: 0.78, ..default() }))).id();
        let root = world.spawn(Transform::default()).id();
        let body = world.spawn((ChildOf(root), Transform::default(), Mesh3d(mesh.clone()), MeshMaterial3d::<crate::toon::Toon>::default())).id();
        let edge = world.spawn((ChildOf(body), Transform::default(), ViewVisibility::HIDDEN, Mesh3d(mesh.clone()), MeshMaterial3d::<crate::toon::Outline>::default(), NotShadowCaster)).id();
        let local = world.spawn((Mesh3d(mesh), MeshMaterial3d::<crate::toon::Toon>::default())).id();
        tag_actor(&mut world.commands(), root, 7);
        world.flush();
        app.update();
        let world = app.world();
        assert_eq!(world.get::<RemoteActor>(root).unwrap().0, 7);
        assert!(world.get::<Detail>(local).is_none());
        assert_eq!(world.get::<PairedOutline>(body).unwrap().0, edge);
        assert!(world.get::<Detail>(edge).is_none());
        assert!(world.get::<InheritActorBounds>(edge).is_some());
        assert!(world.get::<NotShadowCaster>(edge).is_some());

        // 只有本体进入阴影视野，描边仍在主视野外。
        for (distance, tier) in [(35., 1), (70., 2), (40., 1), (5., 0)] {
            let world = app.world_mut();
            world.get_mut::<Transform>(camera).unwrap().translation.z = distance;
            world.entity_mut(body).insert(ViewVisibility::VISIBLE);
            app.update();
            let world = app.world();
            assert!(!world.get::<ViewVisibility>(edge).unwrap().get());
            let detail = world.get::<Detail>(body).unwrap();
            assert_eq!(detail.tier, tier);
            for entity in [body, edge] {
                assert_eq!(world.get::<Mesh3d>(entity).unwrap().0, detail.levels.mesh[tier]);
            }
        }
    }

    #[test]
    fn first_frame_uses_actor_hierarchy() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(PostUpdate, switch);
        let world = app.world_mut();
        world.spawn((MainCamera, Transform::from_xyz(500., 0., 0.), Projection::Perspective(PerspectiveProjection { fov: 0.78, ..default() })));
        let root = world.spawn(Transform::from_xyz(500., 0., 0.)).id();
        let levels = Arc::new(Levels { kind: Kind::Actor, mesh: default(), pending: Mutex::default(), center: Vec3::ZERO, half: Vec3::ONE });
        let actors = [3., 40., 90.].map(|z| {
            world.spawn((
                ChildOf(root), Transform::from_xyz(0., 0., z), Mesh3d::default(),
                Detail { levels: levels.clone(), tier: 0, shadow: 0, proxy: None, casts: false, static_view: 0 },
            )).id()
        });
        app.update();
        assert_eq!(actors.map(|id| app.world().get::<Detail>(id).unwrap().tier), [0, 1, 2]);
    }

    #[test]
    fn actor_and_shadow_share_animated_bounds_after_mesh_upload() {
        use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<SkinnedMeshInverseBindposes>()
            .add_systems(PostUpdate, (update_actor_bounds, copy_actor_bounds).chain().after(AssetEventSystems));
        let world = app.world_mut();
        let source = |width: f32| {
            Mesh::new(PrimitiveTopology::TriangleList, default())
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0., 0., 0.], [width, 0., 0.], [0., 1., 0.]])
                .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 3]))
                .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1., 0., 0., 0.]; 3])
                .with_generated_skinned_mesh_bounds().unwrap()
        };
        let original = world.resource_mut::<Assets<Mesh>>().add(source(1.));
        let original_id = original.id();
        let gpu_mesh = world.resource::<Assets<Mesh>>().reserve_handle();
        let poses = world.resource_mut::<Assets<SkinnedMeshInverseBindposes>>().add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
        let poses_id = poses.id();
        let joint = world.spawn(GlobalTransform::from_translation(Vec3::X * 4.)).id();
        let skin = SkinnedMesh { inverse_bindposes: poses, joints: vec![joint] };
        let levels = Arc::new(Levels { kind: Kind::Actor, mesh: [original, gpu_mesh.clone(), gpu_mesh.clone()], pending: Mutex::default(), center: Vec3::ZERO, half: Vec3::ONE });
        let actor = world.spawn((
            Mesh3d(gpu_mesh),
            GlobalTransform::IDENTITY,
            skin,
            levels.bounds(),
            Detail { levels, tier: 1, shadow: 2, proxy: None, casts: true, static_view: 0 },
            LodActorBounds,
        )).id();
        let shadow = world.spawn((ChildOf(actor), InheritActorBounds, Aabb::from_min_max(Vec3::ZERO, Vec3::ONE))).id();
        app.update();
        for entity in [actor, shadow] {
            let bounds = app.world().get::<Aabb>(entity).unwrap();
            assert_eq!(bounds.center.x, 4.5);
            assert_eq!(bounds.half_extents.x, 0.5);
        }
        app.update();
        *app.world_mut().get_mut::<GlobalTransform>(joint).unwrap() =
            GlobalTransform::from_translation(Vec3::X * 7.);
        app.update();
        for entity in [actor, shadow] {
            let bounds = app.world().get::<Aabb>(entity).unwrap();
            assert_eq!(bounds.center.x, 7.5);
            assert_eq!(bounds.half_extents.x, 0.5);
        }
        // 标记缓存值，确保新增无关的地块和骨架不会触发重算，即使当前用了远档。
        app.world_mut().get_mut::<Aabb>(actor).unwrap().center.x = 100.;
        let _tile = app.world_mut().resource_mut::<Assets<Mesh>>().add(source(5.));
        let _other = app.world_mut().resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
            .add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
        app.update();
        assert_eq!(app.world().get::<Aabb>(actor).unwrap().center.x, 100.);
        app.world_mut().resource_mut::<Assets<Mesh>>().insert(original_id, source(4.)).unwrap();
        app.update();
        for entity in [actor, shadow] {
            assert_eq!(app.world().get::<Aabb>(entity).unwrap().center.x, 9.);
        }
        app.world_mut().resource_mut::<Assets<SkinnedMeshInverseBindposes>>().insert(poses_id,
            SkinnedMeshInverseBindposes::from(vec![Mat4::from_translation(Vec3::X)])).unwrap();
        app.update();
        for entity in [actor, shadow] {
            assert_eq!(app.world().get::<Aabb>(entity).unwrap().center.x, 10.);
        }
    }

    #[test]
    fn shadow_proxy_follows_source_and_despawns() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().add_systems(PostUpdate, (prepare, switch).chain());
        app.world_mut().spawn((SceneSun, DirectionalLight { shadow_maps_enabled: true, ..default() }));
        let camera = app
            .world_mut()
            .spawn((MainCamera, Transform::from_xyz(0., 0., 19.), Projection::Perspective(PerspectiveProjection { fov: 0.78, ..default() })))
            .id();
        let raw =
            grass::mesh((0..100).map(|i| [i as f32 * 0.1, 0., 0., 0.1, 0., 1., 1., 1., 1.]), Vec2::ZERO, Vec2::splat(20.), Shape::Tuft, |_| 0.);
        let full = app.world_mut().resource_mut::<Assets<Mesh>>().add(raw);
        let source = app
            .world_mut()
            .spawn((
                Landscape,
                Mesh3d(full.clone()),
                MeshMaterial3d::<Grass>::default(),
                VisibilityRange { start_margin: 0.0..0.0, end_margin: 115.0..115.0, use_aabb: true },
            ))
            .id();
        app.update();
        let world = app.world_mut();
        let proxy = world.get::<Detail>(source).unwrap().proxy.unwrap();
        assert!(world.get::<NotShadowCaster>(source).is_some());
        assert_eq!(world.get::<Mesh3d>(source).unwrap().0, full);
        assert_ne!(world.get::<Mesh3d>(proxy).unwrap().0, full);
        assert!(!world.get::<RenderLayers>(proxy).unwrap().intersects(&RenderLayers::default()));
        world.get_mut::<Transform>(camera).unwrap().translation.z = 90.;
        app.update();
        let world = app.world_mut();
        assert!(world.get_entity(proxy).is_err());
        assert!(world.get::<NotShadowCaster>(source).is_none());
        assert_ne!(world.get::<Mesh3d>(source).unwrap().0, full);
        world.get_mut::<Transform>(camera).unwrap().translation.z = 19.;
        app.update();
        let world = app.world_mut();
        let proxy = world.get::<Detail>(source).unwrap().proxy.unwrap();
        world.despawn(source);
        assert!(world.get_entity(proxy).is_err());
    }
}
