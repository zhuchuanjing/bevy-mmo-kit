//! 只管理显式登记的静态世界坐标网格。地形高度、寻路、屋顶和镜头遮挡均独立于网格。
use super::{Detail, geometry};
use crate::scene::LandscapeChunk;
use bevy::{
    camera::{primitives::Aabb, visibility::{RenderLayers, VisibilityRange}},
    light::{CascadeShadowConfig, NotShadowCaster},
    math::Affine3A,
    prelude::*,
};

// 在可见范围前再多准备一段。回收带比预取带宽，玩家在边界折返无需重复建模。
const PREFETCH: f32 = 24.;
const RELEASE: f32 = 56.;

#[derive(Default)]
pub(super) struct LastViews {
    cameras: Vec<(Transform, Mat4)>,
    shadows: Vec<(Vec3, f32)>,
}

pub(super) fn update(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    cameras: Query<(&Camera, &Transform, &Projection, Option<&RenderLayers>), With<Camera3d>>,
    suns: Query<(&DirectionalLight, &Transform, &CascadeShadowConfig)>,
    mut last: Local<LastViews>,
    added: Query<(), Added<LandscapeChunk>>,
    chunks: Query<(Entity, &LandscapeChunk, Has<Mesh3d>, Option<&VisibilityRange>, Option<&Detail>)>,
) {
    let layers = RenderLayers::default();
    let views = || cameras.iter().filter(|(c, _, _, l)| c.is_active && l.is_none_or(|l| l.intersects(&layers)));
    let shadows = || suns.iter().filter(|(s, _, _)| s.shadow_maps_enabled).map(|(_, t, c)| {
        (*t.back(), c.bounds.last().copied().unwrap_or_default())
    });
    let keys = || views().map(|(_, t, p, _)| (*t, p.get_clip_from_view()));
    if added.is_empty() && last.cameras.iter().copied().eq(keys()) && last.shadows.iter().copied().eq(shadows()) {
        return;
    }
    last.cameras.clear();
    last.cameras.extend(keys());
    last.shadows.clear();
    last.shadows.extend(shadows());
    let views: Vec<_> = views().map(|(_, transform, projection, _)| {
        let frustum = projection.compute_frustum(&GlobalTransform::from(*transform));
        let spread = match projection {
            Projection::Perspective(p) => (1. + (p.fov * 0.5).tan().powi(2) * (1. + p.aspect_ratio.powi(2))).sqrt(),
            _ => f32::INFINITY,
        };
        (transform.translation, frustum, spread)
    }).collect();
    if views.is_empty() { return; }

    let mut restore = Vec::new();
    for (entity, chunk, resident, range, detail) in &chunks {
        let pad = if resident { RELEASE } else { PREFETCH };
        let bounds = chunk.bounds;
        let center = Vec3::from(bounds.center);
        let half = Vec3::from(bounds.half_extents);
        let expanded = Aabb { center: bounds.center, half_extents: bounds.half_extents + pad };
        let needed = views.iter().any(|(eye, frustum, spread)| {
            let delta = center - *eye;
            if let Some(range) = range {
                // 草簇由 Bevy 按包围盒中心判断距离，保留整圈，转身时无需重新装配。
                return delta.length_squared() <= (range.end_margin.end + pad).powi(2);
            }
            // 与 Bevy 的三维剔除一致，不额外施加球形远裁面，保留超宽屏边缘和水面反射。
            if (delta.abs() - half).max(Vec3::ZERO).length_squared() <= (96. + pad).powi(2)
                || frustum.intersects_obb(&expanded, &Affine3A::IDENTITY, true, false) {
                return true;
            }
            // 太阳侧的遮挡物可能在镜头之外。保留覆盖最外级联的投影走廊。
            last.shadows.iter().any(|&(sun, distance)| {
                let offset = delta - sun * delta.dot(sun).max(0.);
                offset.length_squared() <= (distance * spread * 2. + half.length() + pad).powi(2)
            })
        });
        if needed == resident { continue; }
        if needed {
            restore.push((entity, chunk));
        } else {
            // 移除最后的强句柄，让 Bevy 同时回收 GPU 缓冲和未提交的中、远档顶点。
            if let Some(proxy) = detail.and_then(|d| d.proxy) {
                commands.entity(proxy).despawn();
                commands.entity(entity).remove::<NotShadowCaster>();
            }
            commands.entity(entity).remove::<(Mesh3d, Detail)>();
        }
    }
    for (entity, mesh) in geometry::map_jobs(&restore, |&(entity, chunk)| (entity, chunk.rebuild())) {
        commands.entity(entity).insert(Mesh3d(meshes.add(mesh)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scene::spawn_terrain_chunks, view::MainCamera};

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
}
