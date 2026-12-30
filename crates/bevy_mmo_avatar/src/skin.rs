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
#[path = "skin_lod.rs"]
mod skin_lod;
pub use skin_lod::ActorLod;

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
    #[serde(default)]
    pub lod: Option<ActorLod>,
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
    #[serde(deserialize_with = "crate::tracks::read")]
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
    lod: Option<ActorLod>,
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
        mesh.compress_indices();
        let inverse = if n == 0 {
            None
        } else {
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, self.weights);
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(self.joint_ids));
            mesh = mesh.with_generated_skinned_mesh_bounds().map_err(|e| format!("分件 {} 蒙皮边界无效：{e:?}", self.name))?;
            // Bevy 的动态边界构造需要原始权重和关节编号，先算完边界再紧凑存放。
            // 只压缩能逐值还原的属性，不给长武器和面部骨骼引入量化位移。
            if n <= 256 {
                let Some(VertexAttributeValues::Uint16x4(ids)) = mesh.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { unreachable!() };
                let mut attr = Mesh::ATTRIBUTE_JOINT_INDEX;
                let bytes = VertexAttributeValues::Uint8x4(ids.into_iter().map(|row| row.map(|i| i as u8)).collect());
                attr.format = (&bytes).into();
                mesh.insert_attribute(attr, bytes);
            }
            if let Some(VertexAttributeValues::Float32x4(weights)) = mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)
                && weights.iter().flatten().all(|&w| (w * 255.).round() as u8 as f32 / 255. == w)
            {
                mesh.quantize_joint_weights(bevy::mesh::AttributeQuantization::Unorm8)
                    .map_err(|e| format!("分件 {} 权重压缩失败：{e:?}", self.name))?;
            }
            Some(poses.add(self.inv.iter().map(Mat4::from_cols_array).collect::<Vec<_>>()))
        };
        Ok(Binding { lod: self.lod, name: self.name, mesh: meshes.add(mesh), joints: self.joints, inverse, parent: self.parent })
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
        if let Some(lod) = &self.lod {
            entity.insert(lod.clone());
        }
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
    fn compact_equipment_keeps_bind_bounds_and_exact_weights() {
        for (n, w) in [(256, 1.), (17, 0.5), (257, 0.25)] {
            let part = Part {
                name: "披肩".into(), pos: vec![[0.; 3], [1.; 3], [1., 0., 0.]], norm: vec![[0., 1., 0.]; 3],
                uv: vec![[0.; 2]; 3], indices: vec![0, 1, 2], joints: (0..n).collect(),
                inv: vec![Mat4::IDENTITY.to_cols_array(); n], weights: vec![[w, 1.-w, 0., 0.]; 3],
                joint_ids: vec![[(n-1) as u16, 0, 0, 0]; 3], texture: String::new(), spec: None, slot: String::new(),
                parent: None, orb: false, mask: 0, lod: None,
            };
            let mut meshes = Assets::default();
            let bind = part.prepare(&mut meshes, &mut Assets::default()).unwrap();
            let mesh = meshes.get(&bind.mesh).unwrap();
            assert!(mesh.skinned_mesh_bounds().is_some());
            assert!(matches!(mesh.indices(), Some(Indices::U16(ids)) if ids == &[0, 1, 2]));
            match mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).unwrap() {
                VertexAttributeValues::Uint8x4(ids) => assert_eq!(ids[2][0] as usize, n-1),
                VertexAttributeValues::Uint16x4(ids) => assert_eq!(ids[2][0], 256),
                _ => panic!("装备骨骼编号格式错误"),
            }
            match mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT).unwrap() {
                VertexAttributeValues::Unorm8x4(weights) => assert_eq!(weights[2][0] as f32 / 255., w),
                VertexAttributeValues::Float32x4(weights) => assert_eq!(weights[2][0], w),
                _ => panic!("装备权重格式错误"),
            }
        }
    }

    #[test]
    fn deleting_one_rig_keeps_shared_assets_and_other_instances() {
        let mut world = World::new();
        let roots = [world.spawn_empty().id(), world.spawn_empty().id()];
        let nodes = [Bone { parent: None, t: Vec3::ZERO, q: Quat::IDENTITY, s: Vec3::ONE }, Bone { parent: Some(0), t: Vec3::Y, q: Quat::IDENTITY, s: Vec3::ONE }];
        let mut poses = Assets::<SkinnedMeshInverseBindposes>::default();
        let part = Binding { lod: None, name: "蒙皮件".into(), mesh: default(), joints: vec![1, 0], inverse: Some(poses.add(vec![Mat4::IDENTITY; 2])), parent: None };
        let rigid = Binding { lod: None, name: "挂件".into(), mesh: default(), joints: vec![], inverse: None, parent: Some(1) };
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
