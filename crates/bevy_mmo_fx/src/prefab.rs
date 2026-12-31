//! 旧版 Unity 预制体的相对层级、循环姿态和主贴图偏移。Z 轴翻转由挂点统一处理。
use bevy_mmo_core::curve::{Key, PropertyKey, property, sample, validate_property};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    platform::time::Instant,
    prelude::*,
};
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc};

pub struct PlaybackTime {
    started: Option<Instant>,
    pub elapsed: f64,
}

impl PlaybackTime {
    pub fn new(started: Option<Instant>) -> Self {
        Self { started, elapsed: started.map_or(0., |when| when.elapsed().as_secs_f64()) }
    }

    pub fn advance(&mut self, delta: f64) -> f64 {
        let previous = self.elapsed;
        self.elapsed = self.started.map_or(previous + delta, |when| when.elapsed().as_secs_f64());
        self.elapsed - previous
    }
}

#[derive(Deserialize)]
pub struct Prefab {
    pub nodes: Vec<Node>,
    clips: Vec<Clock>,
    meshes: HashMap<u32, Geometry>,
    pub materials: HashMap<u32, Surface>,
}

#[derive(Deserialize)]
struct Clock {
    owner: usize,
    duration: f32,
    looping: Option<bool>,
}

#[derive(Deserialize)]
pub struct Node {
    pub name: String,
    parent: Option<usize>,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    pub mesh: Option<u32>,
    pub material: Option<u32>,
    track: Option<Track>,
}

#[derive(Deserialize)]
struct Track {
    clip: usize,
    #[serde(default)]
    position: Vec<Key<3>>,
    position_axes: Option<[Vec<PropertyKey>; 3]>,
    #[serde(default)]
    rotation: Vec<Key<4>>,
    #[serde(default)]
    scale: Vec<Key<3>>,
    #[serde(default)]
    u: Vec<Key<1>>,
    #[serde(default)]
    v: Vec<Key<1>>,
    scale_axes: Option<[Vec<PropertyKey>; 3]>,
    tint_axes: Option<[Vec<PropertyKey>; 4]>,
    offset_axes: Option<[Vec<PropertyKey>; 2]>,
}

#[derive(Deserialize)]
struct Geometry {
    positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    uv: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

#[derive(Deserialize)]
pub struct Surface {
    pub shader: String,
    pub texture: u32,
    pub st: Vec4,
    pub tint: Option<Vec4>,
    pub gain: f32,
    pub contrast: f32,
    pub bump: Option<u32>,
    pub bump_st: Option<Vec4>,
    pub amount: Option<f32>,
    pub alpha: Option<f32>,
}

impl Prefab {
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.is_empty() || self.clips.iter().any(|c| c.owner >= self.nodes.len() || !c.duration.is_finite() || c.duration <= 0.) {
            return Err("特效缺少根节点或动画时钟无效".into());
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if n.parent.map_or(i != 0, |p| p >= i) || !n.rotation.is_normalized() || !n.position.is_finite() || !n.scale.is_finite() {
                return Err(format!("特效 {} 节点 {i} 层级或初始姿态错误", n.name));
            }
            match (n.mesh, n.material) {
                (None, None) => {}
                (Some(mesh), Some(mat)) if self.meshes.contains_key(&mesh) && self.materials.contains_key(&mat) => {}
                _ => return Err(format!("特效 {} 网格材质引用无效", n.name)),
            }
            if let Some(t) = &n.track {
                let clock = self.clips.get(t.clip).ok_or_else(|| format!("{} 缺少时钟 {}", n.name, t.clip))?;
                let mut ancestor = Some(i);
                while let Some(k) = ancestor.filter(|&k| k != clock.owner) {
                    ancestor = self.nodes[k].parent;
                }
                if ancestor != Some(clock.owner) || ((!t.u.is_empty() || !t.v.is_empty() || t.offset_axes.is_some() || t.tint_axes.is_some()) && n.material.is_none())
                    || t.offset_axes.is_some() && (!t.u.is_empty() || !t.v.is_empty()) {
                    return Err(format!("{} 动画组件与目标层级不符", n.name));
                }
                for keys in t.tint_axes.iter().flatten().chain(t.offset_axes.iter().flatten()) {
                    validate_property(keys)?;
                }
                for keys in [&t.position, &t.scale] {
                    bevy_mmo_core::curve::validate(keys, clock.duration)?;
                }
                for axes in [&t.position_axes, &t.scale_axes].into_iter().flatten() {
                    for keys in axes {
                        validate_property(keys)?;
                    }
                }
                bevy_mmo_core::curve::validate(&t.rotation, clock.duration)?;
                for keys in [&t.u, &t.v] {
                    bevy_mmo_core::curve::validate(keys, clock.duration)?;
                }
            }
        }
        for (&key, g) in &self.meshes {
            if g.indices.is_empty()
                || !g.indices.len().is_multiple_of(3)
                || g.indices.iter().any(|&i| i as usize >= g.positions.len())
                || g.uv.len() != g.positions.len()
                || g.colors.len() != g.positions.len()
                || g.normals.as_ref().is_some_and(|n| n.len() != g.positions.len() || !n.iter().flatten().all(|v| v.is_finite()))
                || !g.positions.iter().flatten().chain(g.uv.iter().flatten()).chain(g.colors.iter().flatten()).all(|v| v.is_finite())
            {
                return Err(format!("特效网格 {key} 缺少顶点、颜色或索引越界"));
            }
        }
        Ok(())
    }

    pub fn mesh(&self, id: u32) -> Mesh {
        let g = &self.meshes[&id];
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, g.positions.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, g.uv.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, g.colors.clone())
            .with_inserted_indices(Indices::U32(g.indices.clone()));
        if let Some(normals) = &g.normals {
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals.clone());
        }
        mesh
    }

    fn clock_time(&self, clip: usize, elapsed: f64) -> f32 {
        let clock = &self.clips[clip];
        let duration = f64::from(clock.duration);
        (if clock.looping.unwrap_or(true) { elapsed.rem_euclid(duration) } else { elapsed.clamp(0., duration) }) as f32
    }

    pub(crate) fn apply_tint(&self, index: usize, elapsed: f64, tint: &mut Vec4) {
        if let Some(t) = &self.nodes[index].track && let Some(axes) = &t.tint_axes {
            let time = self.clock_time(t.clip, elapsed);
            for (i, keys) in axes.iter().enumerate() {
                tint[i] = property(keys, time, tint[i]);
            }
        }
    }

    pub fn pose(&self, index: usize, elapsed: f64) -> (Transform, Vec4) {
        let n = &self.nodes[index];
        let mut pose = Transform { translation: n.position, rotation: n.rotation, scale: n.scale };
        let mut st = n.material.map_or(Vec4::ZERO, |id| self.materials[&id].st);
        if let Some(t) = &n.track {
            let time = self.clock_time(t.clip, elapsed);
            if let Some([u, v]) = &t.offset_axes {
                st.z = property(u, time, st.z);
                st.w = property(v, time, st.w);
            }
            if !t.position.is_empty() {
                pose.translation = sample(&t.position, time).into();
            }
            if let Some(axes) = &t.position_axes {
                for (axis, keys) in axes.iter().enumerate() {
                    pose.translation[axis] = property(keys, time, pose.translation[axis]);
                }
            }
            if !t.rotation.is_empty() {
                pose.rotation = Quat::from_array(sample(&t.rotation, time)).normalize();
            }
            if !t.scale.is_empty() {
                pose.scale = sample(&t.scale, time).into();
            }
            if let Some(axes) = &t.scale_axes {
                for (axis, keys) in axes.iter().enumerate() {
                    pose.scale[axis] = property(keys, time, pose.scale[axis]);
                }
            }
            if !t.u.is_empty() {
                st.z = sample(&t.u, time)[0];
            }
            if !t.v.is_empty() {
                st.w = sample(&t.v, time)[0];
            }
        }
        (pose, st)
    }

    pub fn hierarchy(&self, commands: &mut Commands, parent: Entity, elapsed: f64) -> Vec<Entity> {
        let mut entities = Vec::with_capacity(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            let owner = n.parent.map_or(parent, |p| entities[p]);
            let id = commands.spawn((ChildOf(owner), self.pose(i, elapsed).0, Visibility::Inherited)).id();
            entities.push(id);
        }
        entities
    }

    pub fn animated(&self) -> impl Iterator<Item = usize> + '_ {
        self.nodes.iter().enumerate().filter_map(|(i, n)| n.track.is_some().then_some(i))
    }
}

/// 可独立挂在任意预制体部件上。恒定显隐只在装配时写入，不加入每帧查询。
#[derive(Component)]
pub struct VisibilityTrack {
    keys: Arc<[PropertyKey]>,
    initial: bool,
    period: Option<f32>,
    elapsed: f32,
}

impl VisibilityTrack {
    pub fn attach(commands: &mut Commands, entity: Entity, keys: Arc<[PropertyKey]>, initial: bool, period: Option<f32>) {
        let track = Self { keys, initial, period, elapsed: 0. };
        let state = track.state();
        let mut part = commands.entity(entity);
        if track.keys.is_empty() {
            // 对象池可能复用上一段带显隐动画的节点。
            part.remove::<Self>().insert(state);
        } else {
            part.insert((state, track));
        }
    }

    fn state(&self) -> Visibility {
        use bevy_mmo_core::curve::{enabled, phase};
        if enabled(&self.keys, phase(self.elapsed, self.period), self.initial) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        }
    }
}

pub fn animate_visibility(time: Res<Time>, mut parts: Query<(&mut VisibilityTrack, &mut Visibility)>) {
    for (mut track, mut visible) in &mut parts {
        track.elapsed += time.delta_secs();
        visible.set_if_neq(track.state());
    }
}

#[test]
fn visibility_follows_own_cycle_and_detaches_on_reuse() {
    let mut app = App::new();
    app.init_resource::<Time>().add_systems(Update, animate_visibility);
    let keys: Vec<PropertyKey> = serde_json::from_str("[[0,0,null,null],[0.5,1,null,null]]").unwrap();
    let world = app.world_mut();
    let entity = world.spawn_empty().id();
    VisibilityTrack::attach(&mut world.commands(), entity, keys.into(), true, Some(1.));
    world.flush();
    assert_eq!(world.get::<Visibility>(entity), Some(&Visibility::Hidden));
    for state in [Visibility::Inherited, Visibility::Hidden] {
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(500));
        app.update();
        assert_eq!(app.world().get::<Visibility>(entity), Some(&state));
    }
    VisibilityTrack::attach(&mut app.world_mut().commands(), entity, Arc::from([]), false, None);
    app.world_mut().flush();
    app.update();
    assert!(app.world().get::<VisibilityTrack>(entity).is_none());
    assert_eq!(app.world().get::<Visibility>(entity), Some(&Visibility::Hidden));
}
