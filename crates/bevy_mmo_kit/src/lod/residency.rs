//! 只管理显式登记的静态世界坐标网格。地形高度、寻路、屋顶和镜头遮挡均独立于网格。
use super::{Detail, geometry, mesh_bytes};
use crate::{scene::LandscapeChunk, scenery::pages::{Page, PageLoader, Pages, Streaming}};
use std::{collections::HashMap, sync::Arc};
use async_lock::Semaphore;
use bevy::{
    camera::{primitives::{Aabb, Frustum}, visibility::{RenderLayers, VisibilityRange}},
    ecs::entity::EntityHashSet,
    light::{CascadeShadowConfig, NotShadowCaster},
    math::Vec3A,
    platform::collections::HashSet,
    prelude::*,
    shape::ViewFrustum,
    tasks::{block_on, poll_once, Task},
};

// 在可见范围前再多准备一段。回收带比预取带宽，玩家在边界折返无需重复建模。
const PREFETCH: f32 = 24.;
const RELEASE: f32 = 56.;
const PARALLEL_READS: usize = 8;
// 只对有唯一跟随角色的场景分段。登录、预览和无角色的离线工具仍按所有相机提交。
const START_RADIUS: f32 = 24.;
const BACKGROUND_BATCH: usize = 6;
const BUILD_TIME: std::time::Duration = std::time::Duration::from_millis(2);
const BUILD_BYTES: usize = 1024 * 1024;

// 只在完整网格之间停下。超过单帧预算的大块仍能单独前进，镜头静止时继续处理。
fn exhausted(count: usize, bytes: usize, elapsed: std::time::Duration) -> bool {
    count >= BACKGROUND_BATCH || bytes >= BUILD_BYTES || (count > 0 && elapsed >= BUILD_TIME)
}

struct Reads(Arc<Semaphore>);

impl Default for Reads {
    fn default() -> Self { Self(Arc::new(Semaphore::new(PARALLEL_READS))) }
}

impl Reads {
    // 名额随实际读取结束归还。下一块不必等渲染线程再轮询一次。
    fn start(&self, loader: &PageLoader, page: Page) -> Task<Result<Vec<u8>, String>> {
        let load = loader.0;
        let slots = self.0.clone();
        let first = slots.try_acquire_arc().map(|permit| (permit, load(page.file())));
        bevy::tasks::IoTaskPool::get().spawn(async move {
            let (permit, task) = match first {
                Some(job) => job,
                None => (slots.acquire_arc().await, load(page.file())),
            };
            let bytes = task.await?;
            drop(permit);
            page.validate(&bytes)?;
            Ok(bytes)
        })
    }
}

#[derive(Resource, Default)]
pub(super) struct LastViews {
    reads: Reads,
    entering: bool,
    focus: Option<Vec2>,
    prefetch_next: bool,
    pub(super) pages: Pages,
    requests: HashMap<Page, Task<Result<Vec<u8>, String>>>,
    failures: HashMap<Page, (u8, String)>,
    waiting: Vec<(f32, Entity)>,
    instances: HashMap<usize, Handle<Mesh>>,
    cameras: Vec<(Transform, Mat4)>,
    shadows: Vec<(Vec3, f32)>,
}

impl LastViews {
    fn report(&mut self, status: &mut Streaming) {
        status.pending = self.waiting.len();
        status.error = self.failures.values().find(|(attempt, _)| *attempt >= 3).map(|(_, error)| error.clone());
        if self.entering && self.waiting.is_empty() {
            self.entering = false;
            self.prefetch_next = true;
        }
    }
}

// 分区包围盒已经是世界坐标。按相机预取四侧和近裁面，保留原来不测远裁面的约定。
struct ViewPlanes([(Vec4, Vec3A); ViewFrustum::FAR_PLANE_IDX]);

impl ViewPlanes {
    fn new(frustum: &Frustum) -> Self {
        Self(std::array::from_fn(|i| {
            let plane = frustum.half_spaces[i];
            (plane.normal_d(), plane.normal().abs())
        }))
    }

    #[inline]
    fn intersects(&self, bounds: &Aabb) -> bool {
        let center = bounds.center.extend(1.);
        for &(plane, normal) in &self.0 {
            if plane.dot(center) + normal.dot(bounds.half_extents) <= 0. {
                return false;
            }
        }
        true
    }
}

// 阴影只需覆盖镜头内、最外级联以内的接收点。沿光线移动投影物的包围盒，
// 对每个裁剪面求可能相交的时间区间。区间没有交集才剔除，保留镜头外的投影物。
struct ShadowSweep([(Vec4, f32); 6]);

impl ShadowSweep {
    fn new(frustum: &Frustum, camera: &Transform, sun: Vec3, distance: f32) -> Self {
        let mut planes = frustum.half_spaces.map(|plane| plane.normal_d());
        let back = *camera.back();
        planes[5] = back.extend(distance - back.dot(camera.translation));
        Self(planes.map(|plane| (plane, plane.truncate().dot(sun))))
    }

    fn intersects(&self, bounds: &Aabb) -> bool {
        let mut start = 0.0_f32;
        let mut end = f32::INFINITY;
        for &(plane, speed) in &self.0 {
            let farthest = plane.dot(bounds.center.extend(1.))
                + plane.truncate().abs().dot(bounds.half_extents.into());
            if speed > 0. {
                end = end.min(farthest / speed);
            } else if speed < 0. {
                start = start.max(farthest / speed);
            } else if farthest < 0. {
                return false;
            }
            if start > end { return false; }
        }
        true
    }
}

pub(super) fn update(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    cameras: Query<(&Camera, &Transform, &Projection, Option<&RenderLayers>), With<Camera3d>>,
    targets: Query<&Transform, With<crate::view::FocusTarget>>,
    suns: Query<(&DirectionalLight, &Transform, &CascadeShadowConfig)>,
    mut last: ResMut<LastViews>,
    added: Query<(), Added<LandscapeChunk>>,
    mut removed: RemovedComponents<LandscapeChunk>,
    loader: Option<Res<PageLoader>>,
    mut status: ResMut<Streaming>,
    chunks: Query<(Entity, &LandscapeChunk, Has<Mesh3d>, Option<&VisibilityRange>, Option<&Detail>)>,
) {
    let dropped = removed.read().count() > 0;
    if chunks.is_empty() {
        if dropped { *last = LastViews::default(); *status = Streaming::default(); }
        return;
    }
    let layers = RenderLayers::default();
    let views = || cameras.iter().filter(|(c, _, _, l)| c.is_active && l.is_none_or(|l| l.intersects(&layers)));
    let shadows = || suns.iter().filter(|(s, _, _)| s.shadow_maps_enabled).map(|(_, t, c)| {
        (*t.back(), c.bounds.last().copied().unwrap_or_default())
    });
    let keys = || views().map(|(_, t, p, _)| (*t, p.get_clip_from_view()));
    let focus = targets.single().ok().map(|t| t.translation.xz());
    // 切图或瞬移时相机可能正在等新位置的遮挡页，不能只依据上帧相机跳过更新。
    let same_focus = last.focus == focus;
    let same_view = !dropped && same_focus && !last.prefetch_next
        && last.cameras.iter().copied().eq(keys()) && last.shadows.iter().copied().eq(shadows());
    // Added 是逐实体过滤。跑图时已经要重算可见块，无需额外扫描所有分区。
    let first_view = last.cameras.is_empty() || dropped;
    let new_chunks = (same_view || first_view) && !added.is_empty();
    if same_view && !new_chunks {
        if !last.waiting.is_empty() {
            assemble(&mut commands, &mut meshes, &mut last, loader.as_deref(), |entity| chunks.get(entity).unwrap().1);
            last.report(&mut status);
        }
        return;
    }
    if first_view && new_chunks {
        last.entering = true;
    }
    last.focus = focus;
    last.prefetch_next = false;
    last.cameras.clear();
    last.cameras.extend(keys());
    last.shadows.clear();
    last.shadows.extend(shadows());
    let entering = last.entering;
    let views: Vec<_> = views().filter(|_| !entering || focus.is_none()).map(|(_, transform, projection, _)| {
        let frustum = projection.compute_frustum(&GlobalTransform::from(*transform));
        let sweeps: Vec<_> = last.shadows.iter().map(|&(sun, distance)|
            ShadowSweep::new(&frustum, transform, sun, distance)).collect();
        (transform.translation, ViewPlanes::new(&frustum), sweeps)
    }).collect();
    // 等候中的实体不等于真正卸载。只在需求集合缩小时扫描已驻留块的共享引用。
    let mut reclaim = dropped;
    let tracked = !(last.pages.is_empty() && last.requests.is_empty() && last.failures.is_empty() && last.instances.is_empty());
    let mut previous = EntityHashSet::default();
    if tracked && !reclaim { previous.extend(last.waiting.iter().map(|&(_, id)| id)); }
    let mut retained = Vec::new();
    let mut restore = std::mem::take(&mut last.waiting);
    restore.clear();
    for (entity, chunk, resident, range, detail) in &chunks {
        let pad = if resident { RELEASE } else if entering { 0. } else { PREFETCH };
        let bounds = chunk.bounds;
        let center = Vec3::from(bounds.center);
        let half = Vec3::from(bounds.half_extents);
        let in_view = views.iter().any(|(eye, frustum, sweeps)| {
            let delta = center - *eye;
            if let Some(range) = range {
                // 草簇由 Bevy 按包围盒中心判断距离，保留整圈，转身时无需重新装配。
                return delta.length_squared() <= (range.end_margin.end + pad).powi(2);
            }
            // 与 Bevy 的三维剔除一致，不额外施加球形远裁面，保留超宽屏边缘和水面反射。
            if (delta.abs() - half).max(Vec3::ZERO).length_squared() <= (96. + pad).powi(2) {
                return true;
            }
            let expanded = Aabb { center: bounds.center, half_extents: bounds.half_extents + pad };
            frustum.intersects(&expanded) || sweeps.iter().any(|sweep| sweep.intersects(&expanded))
        });
        // 视图内已经驻留的块无需重算装配优先级。其余以脚下到分区边缘的水平距离为准。
        let distance = if resident && in_view { None } else {
            focus.map(|point| ((center.xz() - point).abs() - half.xz()).max(Vec2::ZERO).length_squared())
        };
        if in_view || distance.is_some_and(|d| d <= START_RADIUS * START_RADIUS) {
            if tracked { retained.push(chunk); }
            if !resident {
                if !previous.is_empty() { previous.remove(&entity); }
                let distance = distance.unwrap_or_else(|| views.iter().map(|(eye, _, _)| ((center - *eye).abs() - half).max(Vec3::ZERO).length_squared()).fold(f32::INFINITY, f32::min));
                restore.push((distance, entity));
            }
        } else if resident {
            reclaim = true;
            // 移除最后的强句柄，让 Bevy 同时回收 GPU 缓冲和未提交的中、远档顶点。
            if let Some(proxy) = detail.and_then(|d| d.proxy) {
                commands.entity(proxy).despawn();
                commands.entity(entity).remove::<NotShadowCaster>();
            }
            commands.entity(entity).remove::<(Mesh3d, Detail)>();
        }
    }
    // 只有卸载或撤销未完成任务时，才需要按内容摘要重算所有共享引用。
    if tracked && (reclaim || !previous.is_empty()) {
        let mut wanted = HashSet::with_capacity(retained.len());
        let mut instances = HashSet::new();
        for chunk in retained {
            wanted.extend(chunk.pages());
            if !last.instances.is_empty() && let Some((key, _)) = chunk.prototype() { instances.insert(key); }
        }
        last.failures.retain(|key, _| wanted.contains(key));
        last.requests.retain(|key, _| wanted.contains(key));
        last.pages.retain(|key, _| wanted.contains(key));
        last.instances.retain(|key, _| instances.contains(key));
    }
    restore.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    last.waiting = restore;
    if !last.waiting.is_empty() {
        assemble(&mut commands, &mut meshes, &mut last, loader.as_deref(), |entity| chunks.get(entity).unwrap().1);
    }
    last.report(&mut status);
}

// 每帧每个缺失的块只查询一次，异步返回后即使相机静止也要继续装配。
// 保留 ResMut 到实际新增网格时再解引用，纯网络等待和实例复用不标记网格资源已改变。
fn assemble<'a>(commands: &mut Commands, meshes: &mut ResMut<Assets<Mesh>>, state: &mut LastViews,
    loader: Option<&PageLoader>, get: impl Fn(Entity) -> &'a LandscapeChunk) {
    state.requests.retain(|page, task| {
        let Some(result) = block_on(poll_once(task)) else { return true };
        match result {
            Ok(bytes) => {
                state.pages.insert(*page, bytes.into());
                state.failures.remove(page);
            }
            Err(error) => {
                let failure = state.failures.entry(*page).or_default();
                failure.0 += 1;
                failure.1 = format!("地物块 {} 第 {} 次读取失败 {error}", page.file(), failure.0);
                warn!("{}", failure.1);
            }
        }
        false
    });
    let mut jobs = Vec::new();
    let mut building = HashSet::new();
    let mut copies = Vec::new();
    let background = state.focus.is_some() && !state.entering;
    let mut built = 0;
    let mut bytes = 0;
    let mut full = false;
    let start = bevy::platform::time::Instant::now();
    state.waiting.retain(|&(_, id)| {
        // 网络和装配两个名额都满了，剩余实体原序保留，不再查询其所有页。
        if full && state.requests.len() >= 2 * PARALLEL_READS { return true; }
        let chunk = get(id);
        let mut ready = true;
        for page in chunk.pages() {
            if state.pages.contains_key(&page) { continue; }
            ready = false;
            if state.requests.len() >= 2 * PARALLEL_READS { return true; }
            // 渲染繁忙时最多提前准备下一批，避免把整张地图的解压结果积压在任务里。
            if state.failures.get(&page).is_none_or(|(n, _)| *n < 3) {
                let load = loader.expect("场景缺少地物分块读取器");
                state.requests.entry(page).or_insert_with(|| state.reads.start(load, page));
            }
        }
        // 网络仍独立补位，限制首帧后每次交给 LOD 和上传队列的新网格数。
        if !ready || full { return true; }
        if let Some((key, translation)) = chunk.prototype() {
            commands.entity(id).insert(Transform::from_translation(translation));
            if state.instances.contains_key(&key) || !building.insert(key) {
                copies.push((id, key));
                return false;
            }
        }
        if background {
            // 先完成就近的一个块，再以实际构建耗时和上传字节决定是否继续。读页独立补位。
            let mesh = chunk.rebuild_with(&state.pages);
            built += 1;
            bytes += mesh_bytes(&mesh);
            let handle = meshes.add(mesh);
            if let Some((key, _)) = chunk.prototype() { state.instances.insert(key, handle.clone()); }
            commands.entity(id).insert(Mesh3d(handle));
            full = exhausted(built, bytes, start.elapsed());
        } else {
            jobs.push((id, chunk));
        }
        false
    });
    for (id, key, mesh) in geometry::map_jobs(&jobs, |&(id, chunk)| {
        (id, chunk.prototype(), chunk.rebuild_with(&state.pages))
    }) {
        let mesh = meshes.add(mesh);
        if let Some((key, _)) = key { state.instances.insert(key, mesh.clone()); }
        commands.entity(id).insert(Mesh3d(mesh));
    }
    for (id, key) in copies {
        commands.entity(id).insert(Mesh3d(state.instances[&key].clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene::spawn_terrain_chunks, view::MainCamera};

    #[test]
    fn background_limits_preserve_first_progress() {
        assert!(!exhausted(0, 0, BUILD_TIME));
        assert!(!exhausted(1, BUILD_BYTES - 1, std::time::Duration::ZERO));
        assert!(exhausted(1, BUILD_BYTES, std::time::Duration::ZERO));
        assert!(exhausted(1, 1, BUILD_TIME));
        assert!(exhausted(BACKGROUND_BATCH, 6, std::time::Duration::ZERO));
    }

    #[test]
    fn world_boxes_match_identity_obb_at_edges_without_far_culling() {
        use bevy::math::Affine3A;
        let check = |frustum: &Frustum, bounds: Aabb| {
            assert_eq!(ViewPlanes::new(frustum).intersects(&bounds),
                frustum.intersects_obb(&bounds, &Affine3A::IDENTITY, true, false), "{bounds:?}");
        };
        let unit = Frustum(ViewFrustum::from_clip_from_world(&Mat4::IDENTITY));
        let box_at = |center: Vec3| Aabb { center: center.into(), half_extents: Vec3A::splat(0.5) };
        for edge in [1.5_f32.next_down(), 1.5, 1.5_f32.next_up()] {
            for direction in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::NEG_Z] {
                check(&unit, box_at(direction * edge));
            }
        }
        // 单位矩阵的两个 Z 平面同向。用真实透视投影区分近、远裁面。
        let view = Projection::Perspective(PerspectiveProjection { far: 100., ..default() })
            .compute_frustum(&GlobalTransform::IDENTITY);
        let distant = box_at(Vec3::NEG_Z * 500.);
        assert!(!view.intersects_obb_identity(&distant));
        assert!(ViewPlanes::new(&view).intersects(&distant));
        check(&view, distant);

        for pitch in [-0.62, 0.62] {
            let eye = Transform::from_xyz(180., 14., -47.)
                .with_rotation(Quat::from_euler(EulerRot::YXZ, 1.27, pitch, 0.));
            let projection = Projection::Perspective(PerspectiveProjection {
                aspect_ratio: 2.2, far: 110., ..default()
            });
            let frustum = projection.compute_frustum(&GlobalTransform::from(eye));
            for x in -16..=16 {
                for z in -16..=16 {
                    let center = eye.translation + Vec3::new(x as f32 * 13., -8., z as f32 * 17.);
                    for pad in [0., PREFETCH, RELEASE] {
                        check(&frustum, Aabb { center: center.into(), half_extents: Vec3A::new(7., 3., 2.) + pad });
                    }
                }
            }
        }
    }

    #[test]
    fn directional_shadows_only_keep_casters_that_can_reach_visible_receivers() {
        let camera = Transform::from_xyz(45., 4., 70.);
        let frustum = Projection::Perspective(PerspectiveProjection {
            fov: 65_f32.to_radians(), aspect_ratio: 16./9., far: 1000., ..default()
        }).compute_frustum(&GlobalTransform::from(camera));
        let sun = Vec3::new(1., 1., 0.).normalize();
        let sweep = ShadowSweep::new(&frustum, &camera, sun, 150.);
        let bounds = |offset: Vec3| Aabb {
            center: (camera.translation + offset).into(), half_extents: Vec3::splat(2.).into()
        };
        // 屏外高处的物体仍可能投到正前方，反方向及级联以外的物体不会。
        let caster = bounds(Vec3::NEG_Z * 20. + sun * 200.);
        assert!(!frustum.intersects_obb_identity(&caster));
        assert!(sweep.intersects(&caster));
        assert!(!sweep.intersects(&bounds(Vec3::NEG_Z * 20. - sun * 200.)));
        assert!(!sweep.intersects(&bounds(Vec3::NEG_Z * 160.)));
        assert!(!sweep.intersects(&bounds(Vec3::Z * 180.)));
        assert!(sweep.intersects(&bounds(Vec3::new(160., 0., -151.))));
    }

    #[test]
    fn travel_releases_lods_and_rebuilds_visible_tiles_including_reflections() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins(super::super::LodPlugin);
        let world = app.world_mut();
        let eye = world.spawn((Camera3d::default(), MainCamera, Transform::from_xyz(0., 2., -500.))).id();
        let mut materials = Assets::<crate::scene::TerrainMaterial>::default();
        let (land, _) = crate::scene::Ground { diffuse: default(), weights: default(), lightmap: default(),
            micro: default(), scales: vec![1.], scales_y: None, player: Vec4::ZERO }.into_material();
        spawn_terrain_chunks(&mut world.commands(), &mut materials, land, &[0.; 1089],
            [33, 33], Vec2::ZERO, Vec2::splat(32.));
        world.flush();
        let id = world.query_filtered::<Entity, With<LandscapeChunk>>().single(world).unwrap();
        app.update();
        assert!(app.world().get::<Mesh3d>(id).is_none());
        let mirror = app.world_mut().spawn((Camera3d::default(), Transform::from_xyz(0., 2., 40.))).id();
        app.update();
        assert!(app.world().get::<Detail>(id).is_some());
        let old = app.world().get::<Mesh3d>(id).unwrap().id();
        app.world_mut().get_mut::<Camera>(mirror).unwrap().is_active = false;
        app.update();
        assert!(app.world().get::<Mesh3d>(id).is_none());
        assert!(app.world().get::<Detail>(id).is_none());
        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.z = -4.;
        app.update();
        let near = app.world().get::<Mesh3d>(id).unwrap().id();
        let levels = std::sync::Arc::downgrade(&app.world().get::<Detail>(id).unwrap().levels);
        assert_ne!(near, old);
        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.z = -164.;
        app.update();
        assert!(levels.ptr_eq(&std::sync::Arc::downgrade(&app.world().get::<Detail>(id).unwrap().levels)));
        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.z = -500.;
        app.update();
        assert!(app.world().get::<Mesh3d>(id).is_none());
        assert!(levels.upgrade().is_none());
    }

    #[test]
    fn first_view_defers_only_the_outer_band_and_wakes_a_stationary_camera() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins(super::super::LodPlugin);
        let world = app.world_mut();
        let mut materials = Assets::<crate::scene::TerrainMaterial>::default();
        let (land, _) = crate::scene::Ground { diffuse: default(), weights: default(), lightmap: default(),
            micro: default(), scales: vec![1.], scales_y: None, player: Vec4::ZERO }.into_material();
        // 地形在镜头后方 110 米，落在 96 米近景圈与 120 米预取圈之间。
        spawn_terrain_chunks(&mut world.commands(), &mut materials, land, &[0.; 1089],
            [33, 33], Vec2::ZERO, Vec2::splat(32.));
        world.flush();
        let id = world.query_filtered::<Entity, With<LandscapeChunk>>().single(world).unwrap();
        let bounds = world.get::<LandscapeChunk>(id).unwrap().bounds;
        let mut eye = Vec3::from(bounds.center);
        eye.z -= bounds.half_extents.z + 110.;
        world.spawn((Camera3d::default(), MainCamera, Transform::from_translation(eye)));
        app.update();
        assert!(app.world().get::<Mesh3d>(id).is_none());
        assert_eq!(app.world().resource::<Streaming>().pending, 0);
        app.update();
        assert!(app.world().get::<Mesh3d>(id).is_some());
    }

    #[test]
    fn first_frame_uses_player_footprint_then_streams_even_when_idle() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins(super::super::LodPlugin);
        let w = app.world_mut();
        w.spawn((Camera3d::default(), MainCamera, Transform::from_xyz(200., 5., 0.)));
        w.spawn((crate::view::FocusTarget { height: 1. }, Transform::from_xyz(240., 200., 0.)));
        let tile = |x| LandscapeChunk::terrain(vec![0.; 1089].into(), [33,33], Vec2::new(x,0.), Vec2::splat(32.)).next().unwrap();
        let under = w.spawn(tile(239.)).id();
        let far: Vec<_> = (0..15).map(|i| w.spawn(tile(132. + i as f32)).id()).collect();
        let count = |app: &App| far.iter().filter(|&&e| app.world().get::<Mesh3d>(e).is_some()).count();
        app.update();
        assert!(app.world().get::<Mesh3d>(under).is_some());
        assert_eq!(count(&app), 0);
        assert_eq!(app.world().resource::<Streaming>().pending, 0);
        // 时间或字节预算可能先于块数上限耗尽，静止时每帧仍须推进。
        let mut loaded = 0;
        while loaded < far.len() {
            app.update();
            let now = count(&app);
            assert!(now > loaded && now <= loaded + BACKGROUND_BATCH);
            loaded = now;
        }
        assert_eq!(app.world().resource::<Streaming>().pending, 0);
    }

    #[test]
    fn moving_reorders_pending_work_without_changing_the_background_budget() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<LastViews>()
            .init_resource::<Streaming>().add_systems(PostUpdate, update);
        let world = app.world_mut();
        let camera = world.spawn((Camera3d::default(), Transform::IDENTITY)).id();
        let player = world.spawn((crate::view::FocusTarget { height: 1. }, Transform::IDENTITY)).id();
        let ids: Vec<_> = (0..15).map(|i| {
            let origin = Vec2::new(40. + 5. * i as f32, 0.);
            let tile = LandscapeChunk::terrain(vec![0.; 1089].into(), [33, 33], origin, Vec2::splat(32.)).next().unwrap();
            world.spawn(tile).id()
        }).collect();
        let loaded = |app: &App, i| app.world().get::<Mesh3d>(ids[i]).is_some();
        app.update();
        assert!((0..15).all(|i| !loaded(&app, i)));
        app.update();
        let first = (0..ids.len()).take_while(|&i| loaded(&app, i)).count();
        assert!((1..=BACKGROUND_BATCH).contains(&first));
        assert!((first..ids.len()).all(|i| !loaded(&app, i)));
        for id in [player, camera] {
            app.world_mut().get_mut::<Transform>(id).unwrap().translation.x = 180.;
        }
        // 移动后从另一端就近装配，不能越过中间未加载的块继续沿用旧顺序。
        let mut end = ids.len();
        while first < end {
            app.update();
            let before = end;
            while end > first && loaded(&app, end - 1) { end -= 1; }
            assert!((1..=BACKGROUND_BATCH).contains(&(before - end)));
            assert!((0..ids.len()).all(|i| loaded(&app, i) == (i < first || i >= end)));
        }
        assert_eq!(app.world().resource::<Streaming>().pending, 0);
    }

    #[test]
    fn moving_inside_resident_tiles_keeps_mesh_change_tick() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>().init_resource::<LastViews>()
            .init_resource::<Streaming>().add_systems(PostUpdate, update);
        let world = app.world_mut();
        let camera = world.spawn((Camera3d::default(), Transform::from_xyz(8., 5., 8.))).id();
        let tile = LandscapeChunk::terrain(vec![0.; 1089].into(), [33, 33], Vec2::ZERO, Vec2::splat(32.)).next().unwrap();
        let id = world.spawn(tile).id();
        let tick = |app: &App| app.world().resource_ref::<Assets<Mesh>>().last_changed();
        let before = tick(&app);
        app.update();
        let loaded = tick(&app);
        assert_ne!(loaded, before);
        let mesh = app.world().get::<Mesh3d>(id).unwrap().id();
        for x in [9., 10., 12.] {
            app.world_mut().get_mut::<Transform>(camera).unwrap().translation.x = x;
            app.update();
            assert_eq!(app.world().get::<Mesh3d>(id).unwrap().id(), mesh);
            assert_eq!(tick(&app), loaded);
        }
    }

    #[test]
    fn delayed_page_is_shared_and_stale_work_does_not_revive_a_scene() {
        use crate::scenery::pages::Reader;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static READS: AtomicUsize = AtomicUsize::new(0);
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
            .add_plugins(super::super::LodPlugin)
            .insert_resource(PageLoader(|_| {
                READS.fetch_add(1, Ordering::Relaxed);
                bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new).spawn(async { Ok(vec![0;42]) })
            }));
        let mut data = b"MSP1".to_vec();
        for n in [2u32,1,1] { data.extend(n.to_le_bytes()); }
        data.extend([9,76,73,49,253,178,242,175,65,124,158,3,34,169,113,96,6,232,33,31,233,1,127,103,26,198,227,37,19,0,172,202]);
        data.extend(42u32.to_le_bytes());
        data.extend(6u32.to_le_bytes());
        data.extend([0,0,1,0,2,0]);
        for x in [0f32, 8.] {
            for n in [3u32,0,0,0,1,20,3] { data.extend(n.to_le_bytes()); }
            for f in [x,0.,0.,1.] { data.extend(f.to_le_bytes()); }
            data.extend([0;56]);
            for n in [0u16,0,0, 1,0,0, 0,1,0] { data.extend(n.to_le_bytes()); }
        }
        let mut reader = Reader::new(&data,2).unwrap();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let (geometry, instance) = reader.read(3,3,true,true).unwrap();
            let instance = instance.unwrap();
            assert!(instance.page().validate(&[1;42]).is_err());
            if ids.is_empty() {
                // 让前八个任务占住所有名额，放行后不推进 app 即可读完后续块。
                static STARTED: AtomicUsize = AtomicUsize::new(0);
                static GATE: Semaphore = Semaphore::new(0);
                let reads = Reads::default();
                let loader = PageLoader(|_| {
                    STARTED.fetch_add(1, Ordering::SeqCst);
                    bevy::tasks::IoTaskPool::get_or_init(bevy::tasks::TaskPool::new).spawn(async {
                        let _permit = GATE.acquire().await;
                        Ok(vec![0;42])
                    })
                });
                let tasks: Vec<_> = (0..19).map(|_| reads.start(&loader, instance.page())).collect();
                assert_eq!(STARTED.load(Ordering::SeqCst), 8);
                GATE.add_permits(8);
                for _ in 0..500 {
                    if tasks.iter().all(Task::is_finished) { break; }
                    // 单线程测试池只在有新任务时驱动本地队列，不依赖应用更新或绘制。
                    bevy::tasks::IoTaskPool::get().spawn(async {}).detach();
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                assert!(tasks.iter().all(Task::is_finished));
                for task in tasks { assert_eq!(block_on(task).unwrap(), vec![0;42]); }
                assert_eq!(STARTED.load(Ordering::SeqCst), 19);
            }
            ids.push(app.world_mut().spawn((crate::scene::Landscape, LandscapeChunk::instance(&geometry,instance),
                MeshMaterial3d::<crate::surface::Surface>::default())).id());
        }
        reader.finish().unwrap();
        let eye = app.world_mut().spawn((MainCamera, Camera3d::default(), Transform::from_xyz(0., 2., -500.))).id();
        app.update();
        assert_eq!(READS.load(Ordering::Relaxed),0);
        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.z = 10.;
        let before = app.world().resource_ref::<Assets<Mesh>>().last_changed();
        app.update();
        assert_eq!(app.world().resource::<Streaming>().pending,2);
        assert_eq!(app.world().resource_ref::<Assets<Mesh>>().last_changed(), before);
        for _ in 0..200 {
            app.update();
            if app.world().resource::<Streaming>().pending == 0 { break; }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(READS.load(Ordering::Relaxed),1);
        let mesh = |id| app.world().get::<Mesh3d>(id).unwrap().id();
        assert_eq!(mesh(ids[0]),mesh(ids[1]));
        assert_eq!(app.world().get::<Transform>(ids[1]).unwrap().translation.x,8.);

        // 无简化档的原型没有 Detail 缓存。第二个实例重新入场时仍复用已上传的近档。
        let original = mesh(ids[0]);
        assert!(app.world().get::<Detail>(ids[0]).is_none());
        app.world_mut().resource_mut::<Assets<Mesh>>().get_mut_untracked(original).unwrap().take_gpu_data().unwrap();
        app.world_mut().entity_mut(ids[1]).remove::<Mesh3d>();
        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.x = 1.;
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(ids[1]).unwrap().id(), original);
        assert!(app.world().get::<Detail>(ids[1]).is_none());
        assert_eq!(READS.load(Ordering::Relaxed), 1);

        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.z = -500.;
        app.update();
        assert!(app.world().get::<Mesh3d>(ids[0]).is_none());
        app.world_mut().get_mut::<Transform>(eye).unwrap().translation.z = 10.;
        app.update();
        assert_eq!(READS.load(Ordering::Relaxed),2);
        for id in ids { app.world_mut().despawn(id); }
        app.update();
        assert_eq!(app.world().resource::<Streaming>().pending,0);
        assert_eq!(app.world_mut().query::<&Mesh3d>().iter(app.world()).count(),0);
    }
}
