//! 已裁剪的静态地物按视图合批。每个相机和每个方向光级联独立选择原件或合件。
use bevy::{
    camera::{
        CameraProjection,
        primitives::{Aabb, MeshAabb},
        visibility::{CascadesVisibleEntities, SetViewVisibility, VisibilityRange, VisibilitySystems, VisibleEntities},
    },
    light::{CascadeShadowConfig, Cascades, NotShadowCaster, SimulationLightSystems},
    math::Vec3A,
    prelude::*,
};
use bevy_mmo_terrain::{
    gate_anim::{Gate, MovingGate},
    grass::Grass,
    scene::Landscape,
    surface::Surface,
};
use std::{any::TypeId, collections::HashMap};

#[derive(Resource, Default)]
pub struct Mode(pub u8);

pub fn install(app: &mut App) {
    app.init_resource::<Mode>()
        .add_systems(PostUpdate, (prepare::<Surface>, prepare::<Grass>).before(VisibilitySystems::CalculateBounds))
        .add_systems(
            PostUpdate,
            select
                .after(SimulationLightSystems::CheckLightVisibility)
                .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
        );
}

#[derive(Component)]
struct Member {
    target: Entity,
}

type Static = (
    With<Landscape>,
    Without<Gate>,
    Without<MovingGate>,
    Without<NotShadowCaster>,
    Without<VisibilityRange>,
    Without<ChildOf>,
);

// 这些地物已在世界坐标系，源实体保留原有包围盒。合件隐藏且不参与独立可见性判定。
fn prepare<M: Material>(
    mode: Res<Mode>,
    mut commands: Commands,
    added: Query<(Entity, &Mesh3d, &MeshMaterial3d<M>, &Transform), (Static, Added<Landscape>)>,
    materials: Res<Assets<M>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    if mode.0 & 4 != 0 {
        return;
    }
    let mut groups = HashMap::<_, Vec<_>>::new();
    for (entity, mesh, material, transform) in &added {
        if *transform != Transform::IDENTITY
            || !materials
                .get(&material.0)
                .is_some_and(|m| matches!(m.alpha_mode(), AlphaMode::Opaque | AlphaMode::Mask(_)))
        {
            continue;
        }
        let Some(src) = meshes.get(&mesh.0) else { continue };
        // 仅缓存小网格对，避免把大块地物的顶点和索引整份复制。
        if src.count_vertices() > 2048 {
            continue;
        }
        let Some(aabb) = src.get_aabb() else { continue };
        let center = aabb.center;
        groups.entry(material.0.clone()).or_default().push((entity, mesh.0.id(), center));
    }
    let mut total = 0;
    for (material, mut items) in groups {
        // 空间就近配对，合件不再递归合并。只保留一份额外的顶点与索引。
        while let Some((left, first, p)) = items.pop() {
            let Some((i, _)) = items
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| p.distance_squared(a.2).total_cmp(&p.distance_squared(b.2)))
            else {
                break;
            };
            let (right, second, _) = items.swap_remove(i);
            let (a, b) = (meshes.get(first).unwrap(), meshes.get(second).unwrap());
            if a.attributes().map(|(a, _)| a.id).ne(b.attributes().map(|(a, _)| a.id)) {
                continue;
            }
            let mut combined = a.clone();
            if combined.merge(b).is_err() {
                continue;
            }
            let target = commands
                .spawn((
                    ChildOf(left),
                    Visibility::Hidden,
                    Mesh3d(meshes.add(combined)),
                    MeshMaterial3d(material.clone()),
                ))
                .id();
            for member in [left, right] {
                commands.entity(member).insert(Member { target });
            }
            total += 1;
        }
    }
    if total > 0 {
        info!("逐视图合批准备 {} 对 {}", total, std::any::type_name::<M>());
    }
}

// 级联正交包围盒比本级实际能接收阴影的视锥宽。沿光线投影后，
// 投影区间不相交的静态投影物不可能遮住该级接收者。不能按相机可见性删画外投影。
struct Footprint {
    axes: [(Vec3A, f32, f32); 6],
}
impl Footprint {
    fn new(corners: [Vec3A; 8], sun: Vec3A, pad: f32) -> Self {
        let axes = [(4, 5), (5, 6), (0, 4), (1, 5), (2, 6), (3, 7)].map(|(i, j)| {
            let axis = sun.cross(corners[i] - corners[j]).normalize_or_zero();
            let mut lo = f32::INFINITY;
            let mut hi = f32::NEG_INFINITY;
            for p in corners {
                lo = lo.min(axis.dot(p));
                hi = hi.max(axis.dot(p));
            }
            (axis, lo - pad, hi + pad)
        });
        Self { axes }
    }
    fn intersects(&self, aabb: &Aabb) -> bool {
        self.axes.iter().all(|(axis, min, max)| {
            let center = axis.dot(aabb.center);
            let radius = axis.abs().dot(aabb.half_extents);
            center + radius >= *min && center - radius <= *max
        })
    }
}

#[derive(Default)]
struct Scratch {
    first: bevy::ecs::entity::EntityHashMap<usize>,
}

impl Scratch {
    fn batch(&mut self, items: &mut Vec<Entity>, members: &Query<&Member>, visible: &mut Query<&mut ViewVisibility>) {
        self.first.clear();
        let mut changed = false;
        for i in 0..items.len() {
            let Ok(group) = members.get(items[i]) else { continue };
            let Some(prev) = self.first.insert(group.target, i) else { continue };
            let Ok(mut v) = visible.get_mut(group.target) else { continue };
            v.set_visible();
            items[prev] = group.target;
            items[i] = Entity::PLACEHOLDER;
            changed = true;
        }
        // Bevy 在提取时用有序差集追踪新增和消失的实体。
        if changed {
            items.retain(|&e| e != Entity::PLACEHOLDER);
            items.sort_unstable();
        }
    }
}

fn select(
    mode: Res<Mode>,
    mut cameras: Query<(&Projection, &GlobalTransform, &Camera, &mut VisibleEntities)>,
    mut lights: Query<(
        &DirectionalLight,
        &GlobalTransform,
        &CascadeShadowConfig,
        &Cascades,
        &mut CascadesVisibleEntities,
    )>,
    bounds: Query<
        (&Aabb, &GlobalTransform),
        (Static, Or<(With<MeshMaterial3d<Surface>>, With<MeshMaterial3d<Grass>>)>),
    >,
    members: Query<&Member>,
    mut visible: Query<&mut ViewVisibility>,
    mut temp: Local<Scratch>,
) {
    let merge = mode.0 & 1 != 0;
    let clip = mode.0 & 2 != 0;
    if merge {
        for (_, _, cam, mut lists) in &mut cameras {
            if cam.is_active {
                temp.batch(lists.get_mut(TypeId::of::<Mesh3d>()), &members, &mut visible);
            }
        }
    }
    if !merge && !clip {
        return;
    }
    for (light, pose, config, cascades, mut lists) in &mut lights {
        for (view, levels) in &mut lists.entities {
            let Ok((Projection::Perspective(proj), camera, cam, _)) = cameras.get_mut(*view) else { continue };
            if !cam.is_active || cam.sub_camera_view.is_some() {
                continue;
            }
            let Some(splits) = cascades.cascades.get(view) else { continue };
            for (idx, (level, split)) in levels.iter_mut().zip(splits).enumerate() {
                let items = &mut level.entities;
                if clip {
                    let near = if idx == 0 { 0. } else { config.bounds[idx - 1] * (1. - config.overlap_proportion) };
                    let far = config.bounds[idx];
                    let corners = proj.get_frustum_corners(-near, -far).map(|p| camera.affine().transform_point3a(p));
                    // 给法线偏移、PCF 核、时域抖动和树冠风动预留边界。
                    let pad = 2. + (8. + light.shadow_normal_bias.abs() * 2.) * split.texel_size;
                    let footprint = Footprint::new(corners, Vec3A::from(pose.rotation() * Vec3::Z), pad);
                    items.retain(|e| match bounds.get(*e) {
                        Ok((aabb, t)) if *t == GlobalTransform::IDENTITY => footprint.intersects(aabb),
                        _ => true,
                    });
                }
                if merge {
                    temp.batch(items, &members, &mut visible);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
