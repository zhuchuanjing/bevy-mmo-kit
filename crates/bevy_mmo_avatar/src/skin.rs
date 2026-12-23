//! 角色保留原局部骨架、顶点和列主序逆绑定矩阵，世界根统一反转 Z。
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::DynamicSkinnedMeshBounds,
    mesh::{
        Indices, PrimitiveTopology, VertexAttributeValues,
        skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    },
    prelude::*,
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Bone {
    pub parent: Option<usize>,
    pub t: Vec3,
    pub q: Quat,
    pub s: Vec3,
}
#[derive(Deserialize)]
pub struct Part {
    pub name: String,
    pub pos: Vec<[f32; 3]>,
    pub norm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub joints: Vec<usize>,
    pub inv: Vec<[f32; 16]>,
    pub weights: Vec<[f32; 4]>,
    pub joint_ids: Vec<[u16; 4]>,
    pub texture: String,
    pub spec: Option<String>,
    pub slot: String,
    pub parent: Option<usize>,
    #[serde(default)]
    pub orb: bool,
    #[serde(default)]
    pub mask: u64,
}
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Track {
    pub t: Vec<[f32; 4]>,
    pub q: Vec<[f32; 5]>,
    pub s: Vec<[f32; 4]>,
}
#[derive(Deserialize)]
pub struct Clip {
    pub duration: f32,
    pub tracks: Vec<Track>,
}
pub fn keys<const N: usize>(v: &[[f32; N]], t: f32) -> Option<([f32; N], [f32; N], f32)> {
    let first = *v.first()?;
    if v.len() == 1 || t.is_nan() || t < first[0] {
        return Some((first, first, 0.));
    }
    let last = v[v.len() - 1];
    if t >= last[0] {
        return Some((last, last, 0.));
    }
    // 定频导出的轨道常用同一采样步长。验证真实时间边界后直接取两帧，对删帧或非等距轨道仍精确查找。
    let i = match v.len() {
        2 => 1,
        3 => if v[1][0] <= t { 2 } else { 1 },
        4..=7 => v.partition_point(|k| k[0] <= t),
        _ => {
            let guess = ((t - first[0]) / (last[0] - first[0]) * (v.len() - 1) as f32) as usize;
            let index = guess.min(v.len() - 2);
            if v[index][0] <= t && t < v[index + 1][0] {
                index + 1
            } else {
                v.partition_point(|k| k[0] <= t)
            }
        }
    };
    let a = v[i.saturating_sub(1)];
    let b = v[i.min(v.len() - 1)];
    Some((a, b, if b[0] > a[0] { (t - a[0]) / (b[0] - a[0]) } else { 0. }))
}
fn vector(v: &[[f32; 4]], t: f32, rest: Vec3) -> Vec3 {
    keys(v, t).map_or(rest, |(a, b, u)| {
        let first = Vec3::from_slice(&a[1..]);
        if u == 0. || a[1..] == b[1..] { first } else { first.lerp(Vec3::from_slice(&b[1..]), u) }
    })
}
impl Track {
    pub fn pose(&self, t: f32, rest: &Bone) -> Transform {
        let q = keys(&self.q, t).map_or(rest.q, |(a, b, u)| {
            let first = Quat::from_slice(&a[1..]).normalize();
            if u == 0. || a[1..] == b[1..] {
                first
            } else {
                first.slerp(Quat::from_slice(&b[1..]).normalize(), u)
            }
        });
        Transform { translation: vector(&self.t, t, rest.t), rotation: q.normalize(), scale: vector(&self.s, t, rest.s) }
    }
}

impl Clip {
    pub fn validate(&self, nodes: &[Bone]) -> Result<(), String> {
        if !self.duration.is_finite() || self.duration < 0. || self.tracks.len() != nodes.len() {
            return Err(format!("动作时长 {} 秒，轨道数 {}，骨骼数 {}", self.duration, self.tracks.len(), nodes.len()));
        }
        fn ordered<const N: usize>(keys: &[[f32; N]]) -> bool {
            keys.iter().flatten().all(|v| v.is_finite()) && keys.windows(2).all(|pair| pair[0][0] <= pair[1][0])
        }
        for (index, track) in self.tracks.iter().enumerate() {
            if !ordered(&track.t) || !ordered(&track.s) || !ordered(&track.q) || track.q.iter().any(|q| Quat::from_slice(&q[1..]).length_squared() <= f32::EPSILON) {
                return Err(format!("骨骼 {index} 动作关键帧数值或时间顺序无效"));
            }
        }
        Ok(())
    }
}

pub fn skeleton<B: Bundle>(commands: &mut Commands, root: Entity, nodes: &[Bone], mut tag: impl FnMut(usize) -> B) -> Result<Vec<Entity>, String> {
    // 校验在创建前完成，不在错误分支留下半副骨架。
    for (index, b) in nodes.iter().enumerate() {
        if b.parent.is_some_and(|p| p >= index) || !b.t.is_finite() || !b.s.is_finite() || !b.q.is_finite() || b.q.length_squared() <= f32::EPSILON {
            return Err(format!("骨骼 {index} 父节点 {:?} 或局部变换无效", b.parent));
        }
    }
    let mut bones = Vec::with_capacity(nodes.len());
    for (index, b) in nodes.iter().enumerate() {
        let parent = b.parent.map_or(root, |i| bones[i]);
        let pose = Transform { translation: b.t, rotation: b.q.normalize(), scale: b.s };
        bones.push(commands.spawn((ChildOf(parent), pose, Visibility::Inherited, tag(index))).id());
    }
    Ok(bones)
}

pub struct Binding {
    name: String,
    pub mesh: Handle<Mesh>,
    joints: Vec<usize>,
    inverse: Option<Handle<SkinnedMeshInverseBindposes>>,
    parent: Option<usize>,
}

impl Part {
    pub fn prepare(mut self, meshes: &mut Assets<Mesh>, poses: &mut Assets<SkinnedMeshInverseBindposes>) -> Result<Binding, String> {
        let count = self.pos.len();
        if count == 0 || self.norm.len() != count || self.uv.len() != count || !self.indices.len().is_multiple_of(3) || self.indices.iter().any(|&i| i as usize >= count) {
            return Err(format!("分件 {} 顶点 {}，法线 {}，UV {}，索引 {}，网格无效", self.name, count, self.norm.len(), self.uv.len(), self.indices.len()));
        }
        let n = self.joints.len();
        let bound = if n == 0 { 0 } else { count };
        if self.inv.len() != n || self.weights.len() != bound || self.joint_ids.len() != bound || self.joint_ids.iter().flatten().any(|&j| usize::from(j) >= n) {
            return Err(format!("分件 {} 骨骼 {}，逆绑定 {}，权重 {}，关节索引 {}，蒙皮无效", self.name, n, self.inv.len(), self.weights.len(), self.joint_ids.len()));
        }
        for uv in &mut self.uv {
            uv[1] = 1. - uv[1];
        }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.norm)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uv)
            .with_inserted_indices(Indices::U32(self.indices));
        let inverse = if n == 0 {
            None
        } else {
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, self.weights);
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(self.joint_ids));
            mesh = mesh.with_generated_skinned_mesh_bounds().map_err(|e| format!("分件 {} 蒙皮边界无效：{e:?}", self.name))?;
            Some(poses.add(self.inv.iter().map(Mat4::from_cols_array).collect::<Vec<_>>()))
        };
        Ok(Binding { name: self.name, mesh: meshes.add(mesh), joints: self.joints, inverse, parent: self.parent })
    }
}

impl Binding {
    pub fn attach<M: Material>(&self, commands: &mut Commands, root: Entity, bones: &[Entity], material: Handle<M>) -> Result<Entity, String> {
        let joint = |i: usize| bones.get(i).copied().ok_or_else(|| format!("分件 {} 骨骼 {i} 超出骨架长度 {}", self.name, bones.len()));
        let parent = self.parent.map(joint).transpose()?.unwrap_or(root);
        let skin = if let Some(inverse) = &self.inverse {
            let joints = self.joints.iter().copied().map(joint).collect::<Result<_, _>>()?;
            Some(SkinnedMesh { joints, inverse_bindposes: inverse.clone() })
        } else {
            None
        };
        let mut entity = commands.spawn((Name::new(self.name.clone()), Mesh3d(self.mesh.clone()), MeshMaterial3d(material), ChildOf(parent)));
        if let Some(skin) = skin {
            entity.insert((DynamicSkinnedMeshBounds, skin));
        }
        Ok(entity.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_pose_keeps_missing_channels_and_shortest_rotation() {
        let bone = Bone { parent: None, t: Vec3::ZERO, q: Quat::IDENTITY, s: Vec3::new(1., 2., 3.) };
        let track = Track { t: vec![[0., 2., 3., 4.], [1., 4., 5., 6.]], q: vec![[0., 0., 0., 0., 1.], [1., 0., 0., 0., -1.]], s: vec![] };
        let mut clip = Clip { duration: 1., tracks: vec![track] };
        clip.validate(std::slice::from_ref(&bone)).unwrap();
        let pose = clip.tracks[0].pose(0.5, &bone);
        assert_eq!(pose.translation, Vec3::new(3., 4., 5.));
        assert_eq!(pose.scale, bone.s);
        assert!(pose.rotation.abs_diff_eq(Quat::IDENTITY, 1e-6));
        clip.tracks[0].t.reverse();
        assert!(clip.validate(&[bone]).is_err());
    }

    #[test]
    fn sampling_endpoints_keeps_single_and_duplicate_keys() {
        let values = [[0., 1.], [0., 2.], [1., 3.]];
        assert_eq!(keys(&values, -1.), Some((values[0], values[0], 0.)));
        assert_eq!(keys(&values, 0.), Some((values[1], values[2], 0.)));
        assert_eq!(keys(&values, 1.), Some((values[2], values[2], 0.)));
        assert_eq!(keys(&values[..1], 8.), Some((values[0], values[0], 0.)));
    }

    #[test]
    fn estimated_key_matches_search_on_nonuniform_tracks() {
        let times = [0., 0.01, 0.01, 0.05, 0.09, 0.21, 0.30, 0.31, 0.49, 0.51, 0.82, 1.];
        let values = times.map(|t| [t, t * 2.]);
        for len in 1..=values.len() {
            let track = &values[..len];
            for t in (-25..=125).map(|i| i as f32 * 0.01).chain(times) {
                let i = track.partition_point(|k| k[0] <= t);
                let a = track[i.saturating_sub(1)];
                let b = track[i.min(len - 1)];
                let weight = if b[0] > a[0] { (t - a[0]) / (b[0] - a[0]) } else { 0. };
                assert_eq!(keys(track, t), Some((a, b, weight)), "{len} 帧，时刻 {t}");
            }
        }
    }

    #[test]
    fn deleting_one_rig_keeps_shared_assets_and_other_instances() {
        let mut world = World::new();
        let roots = [world.spawn_empty().id(), world.spawn_empty().id()];
        let nodes = [Bone { parent: None, t: Vec3::ZERO, q: Quat::IDENTITY, s: Vec3::ONE }, Bone { parent: Some(0), t: Vec3::Y, q: Quat::IDENTITY, s: Vec3::ONE }];
        let mut poses = Assets::<SkinnedMeshInverseBindposes>::default();
        let part = Binding { name: "蒙皮件".into(), mesh: default(), joints: vec![1, 0], inverse: Some(poses.add(vec![Mat4::IDENTITY; 2])), parent: None };
        let rigid = Binding { name: "挂件".into(), mesh: default(), joints: vec![], inverse: None, parent: Some(1) };
        let instances = roots.map(|root| {
            let mut cmd = world.commands();
            let bones = skeleton(&mut cmd, root, &nodes, |_| ()).unwrap();
            let skin = part.attach(&mut cmd, root, &bones, Handle::<StandardMaterial>::default()).unwrap();
            let item = rigid.attach(&mut cmd, root, &bones, Handle::<StandardMaterial>::default()).unwrap();
            (bones, skin, item)
        });
        world.flush();
        for (bones, skin, item) in &instances {
            assert_eq!(world.get::<ChildOf>(*item).unwrap().parent(), bones[1]);
            assert_eq!(world.get::<SkinnedMesh>(*skin).unwrap().joints.as_slice(), &[bones[1], bones[0]]);
        }
        world.despawn(roots[0]);
        for (index, (bones, skin, item)) in instances.iter().enumerate() {
            for &entity in bones.iter().chain([skin, item]) {
                assert_eq!(world.get_entity(entity).is_ok(), index == 1);
            }
        }
    }
}
