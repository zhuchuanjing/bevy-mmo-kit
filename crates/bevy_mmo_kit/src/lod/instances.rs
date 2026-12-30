//! 静态地物在可见范围内按当前细节档合并。仍由 Bevy 做视锥剔除、阴影选择和可见行重排。
use super::{Detail, Grass, Surface, switch};
use crate::scene::LandscapeChunk;
use bevy::{
    asset::{AssetEventSystems, RenderAssetUsages},
    camera::{
        primitives::Aabb,
        visibility::{NoAutoAabb, VisibilityRange},
    },
    mesh::{Indices, MeshTag, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexAttributeValues as Values},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat,
    },
    shader::ShaderRef,
    transform::TransformSystems,
};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

/// 在添加 LodPlugin 前插入。未选择此路径的设备不分配实例纹理，也不注册额外的材质管线。
#[derive(Resource)]
pub struct TopologyInstances;

pub(super) fn install(app: &mut App) {
    if !app.world().contains_resource::<TopologyInstances>() {
        return;
    }
    app.add_plugins((MaterialPlugin::<Props>::default(), MaterialPlugin::<Crowns>::default()))
        .add_systems(PostUpdate, candidates.before(switch))
        .add_systems(PostUpdate, batch.after(switch).before(TransformSystems::Propagate).before(AssetEventSystems));
}

#[derive(Component)]
struct Repeated;

// 分区装配之前只遍历本次创建的场景块。MSP1 同一索引串只占一份 Arc，
// 用其地址和材质身份排除整图仅出现一次的物件。地址不跨帧保存，最终仍逐项比较索引。
fn candidates(
    mut commands: Commands,
    added: Query<
        (Entity, &LandscapeChunk, Option<&MeshMaterial3d<Surface>>, Option<&MeshMaterial3d<Grass>>),
        Added<LandscapeChunk>,
    >,
) {
    let mut first = HashMap::new();
    for (id, chunk, prop, crown) in &added {
        let Some(indices) = chunk.topology() else { continue };
        let key = (indices.as_ptr(), prop.map(|p| p.0.id()), crown.map(|c| c.0.id()));
        match first.entry(key) {
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(Some(id));
            }
            std::collections::hash_map::Entry::Occupied(mut e) => {
                if let Some(other) = e.get_mut().take() {
                    commands.entity(other).insert(Repeated);
                }
                commands.entity(id).insert(Repeated);
            }
        }
    }
}

type Props = ExtendedMaterial<Surface, VertexTable>;
type Crowns = ExtendedMaterial<Grass, VertexTable>;

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
struct VertexTable {
    #[texture(15, sample_type = "u_int", visibility(vertex))]
    texture: Handle<Image>,
}

impl MaterialExtension for VertexTable {
    fn vertex_shader() -> ShaderRef {
        bevy_mmo_terrain::shaders::paths().grass.into()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn specialize(
        _: &MaterialExtensionPipeline,
        desc: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        desc.vertex.shader_defs.push("INSTANCE_PAGE".into());
        // 共享顶点流仅含编号，片元接口仍然收到完整的法线、两套 UV 和颜色。
        if let Some(fragment) = desc.fragment.as_mut() {
            for name in ["VERTEX_UVS_A", "VERTEX_UVS_B", "VERTEX_NORMALS", "VERTEX_COLORS"] {
                fragment.shader_defs.push(name.into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
enum Base {
    Prop(Handle<Surface>),
    Crown(Handle<Grass>),
}

#[derive(Hash, PartialEq, Eq)]
struct Topology {
    base: Base,
    level: usize,
    vertices: usize,
    indices: Vec<u32>,
}

struct Candidate {
    owner: Entity,
    mesh: AssetId<Mesh>,
    words: Vec<u8>,
}

// 索引、法线和两个 UV 必须精确匹配当前细节档。草、骨骼、透明混合和动态机关不进入表。
fn encode(mesh: &Mesh) -> Option<(usize, Vec<u32>, Vec<u8>)> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let (Values::Float32x3(xyz), Values::Float32x3(normals), Values::Float32x2(uv), Values::Float32x2(light), colors) = (
        mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).ok()?,
        mesh.try_attribute(Mesh::ATTRIBUTE_NORMAL).ok()?,
        mesh.try_attribute(Mesh::ATTRIBUTE_UV_0).ok()?,
        mesh.try_attribute(Mesh::ATTRIBUTE_UV_1).ok()?,
        mesh.try_attribute(Mesh::ATTRIBUTE_COLOR).ok()?,
    ) else {
        return None;
    };
    let n = xyz.len();
    if n == 0 || n > 65535 || [normals.len(), uv.len(), light.len(), colors.len()].iter().any(|&v| v != n) {
        return None;
    }
    let ids = mesh.indices()?;
    if ids.is_empty() || !ids.len().is_multiple_of(3) || ids.iter().any(|i| i >= n) {
        return None;
    }
    let mut bytes = Vec::with_capacity(n * 52);
    for i in 0..n {
        let color = match colors {
            Values::Float32x4(c) if c[i][3] == 1. => c[i],
            Values::Unorm8x4(c) if c[i][3] == 255 => c[i].map(|v| v as f32 / 255.),
            _ => return None,
        };
        for f in xyz[i].iter().chain(&uv[i]).chain(&light[i]).chain(&color[..3]).chain(&normals[i]) {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    Some((n, ids.iter().map(|id| id as u32).collect(), bytes))
}

fn table(rows: &[Candidate]) -> Image {
    let len: usize = rows.iter().map(|v| v.words.len()).sum();
    let pixels = len.div_ceil(16);
    let height = pixels.div_ceil(2048);
    let width = pixels.div_ceil(height);
    let mut bytes = Vec::with_capacity(width * height * 16);
    for row in rows {
        bytes.extend_from_slice(&row.words);
    }
    bytes.resize(width * height * 16, 0);
    Image::new(
        Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba32Uint,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn shared_mesh(key: &Topology) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, (0..key.vertices).map(|i| [i as f32, 0., 0.]).collect::<Vec<_>>())
        .with_inserted_indices(Indices::U32(key.indices.clone()));
    mesh.compress_indices();
    mesh
}

enum Paint {
    Prop(Handle<Surface>, Handle<Props>),
    Crown(Handle<Grass>, Handle<Crowns>),
}
struct Group {
    mesh: Handle<Mesh>,
    paint: Paint,
}
struct Row {
    first: u32,
    group: Arc<Group>,
}

struct Object {
    base: Base,
    bounds: Aabb,
    // 主视图和独立阴影可同时使用同一物件的不同细节档。
    active: [Option<(Entity, AssetId<Mesh>)>; 2],
    prepared: HashMap<AssetId<Mesh>, Row>,
    pending: Vec<Arc<Topology>>,
}

impl Object {
    fn original(&self, commands: &mut Commands, id: Entity) {
        let Ok(mut e) = commands.get_entity(id) else { return };
        e.remove::<(MeshTag, MeshMaterial3d<Props>, MeshMaterial3d<Crowns>)>();
        match &self.base {
            Base::Prop(base) => {
                e.insert(MeshMaterial3d(base.clone()));
            }
            Base::Crown(base) => {
                e.insert(MeshMaterial3d(base.clone()));
            }
        }
    }

    fn apply(&self, commands: &mut Commands, id: Entity, row: &Row) {
        let Ok(mut e) = commands.get_entity(id) else { return };
        e.insert((self.bounds, NoAutoAabb, Mesh3d(row.group.mesh.clone()), MeshTag::new(row.first)));
        match &row.group.paint {
            Paint::Prop(_, p) => {
                e.remove::<MeshMaterial3d<Surface>>().insert(MeshMaterial3d(p.clone()));
            }
            Paint::Crown(_, p) => {
                e.remove::<MeshMaterial3d<Grass>>().insert(MeshMaterial3d(p.clone()));
            }
        }
    }
}

#[derive(Default)]
struct Batches {
    objects: HashMap<Entity, Object>,
    waiting: HashMap<Arc<Topology>, Vec<Candidate>>,
    groups: Vec<Weak<Group>>,
}

impl Batches {
    fn leave(&mut self, commands: &mut Commands, owner: Entity) {
        let Some(obj) = self.objects.remove(&owner) else { return };
        obj.original(commands, owner);
        for key in obj.pending {
            if let Some(rows) = self.waiting.get_mut(&key) {
                rows.retain(|r| r.owner != owner);
                if rows.is_empty() {
                    self.waiting.remove(&key);
                }
            }
        }
    }

    fn register(
        &mut self,
        owner: Entity,
        mesh: AssetId<Mesh>,
        level: usize,
        meshes: &Assets<Mesh>,
        ready: &mut Vec<Arc<Topology>>,
    ) {
        let obj = self.objects.get_mut(&owner).unwrap();
        if obj.prepared.contains_key(&mesh) || obj.pending.iter().any(|k| self.waiting[k].iter().any(|r| r.mesh == mesh)) {
            return;
        }
        let Some((vertices, indices, words)) = meshes.get(mesh).and_then(encode) else { return };
        let key = Arc::new(Topology { base: obj.base.clone(), level, vertices, indices });
        let candidates = self.waiting.entry(key.clone()).or_default();
        if candidates.len() == 1 {
            ready.push(key.clone());
        }
        candidates.push(Candidate { owner, mesh, words });
        obj.pending.push(key);
    }
}

fn batch(
    mut commands: Commands,
    mut cache: Local<Batches>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    surfaces: Res<Assets<Surface>>,
    plants: Res<Assets<Grass>>,
    mut props: ResMut<Assets<Props>>,
    mut crowns: ResMut<Assets<Crowns>>,
    mut removed: RemovedComponents<Mesh3d>,
    changed: Query<
        (
            Entity,
            &Mesh3d,
            &LandscapeChunk,
            Option<&MeshMaterial3d<Surface>>,
            Option<&MeshMaterial3d<Grass>>,
            Option<&Detail>,
            Option<&MeshTag>,
        ),
        (Changed<Mesh3d>, With<Repeated>, Without<VisibilityRange>),
    >,
    shadows: Query<
        (Entity, &Mesh3d, &ChildOf),
        (Changed<Mesh3d>, With<bevy::camera::visibility::RenderLayers>, Without<LandscapeChunk>),
    >,
    details: Query<&Detail>,
) {
    let cache = &mut *cache;
    let mut reclaimed = false;
    for owner in removed.read() {
        if cache.objects.contains_key(&owner) {
            cache.leave(&mut commands, owner);
            reclaimed = true;
        }
    }
    // 改动过的原材质继续控制地表积雪、屋顶遮蔽、触碰与前帧风动。
    if reclaimed || surfaces.is_changed() || plants.is_changed() {
        cache.groups.retain(|weak| {
            let Some(group) = weak.upgrade() else { return false };
            match &group.paint {
                Paint::Prop(base, out) if surfaces.is_changed() => {
                    if let Some(current) = surfaces.get(base)
                        && props.get(out).is_some_and(|m| m.base != *current)
                    {
                        props.get_mut(out).unwrap().base = current.clone();
                    }
                }
                Paint::Crown(base, out) if plants.is_changed() => {
                    if let Some(current) = plants.get(base)
                        && crowns.get(out).is_some_and(|m| m.base != *current)
                    {
                        crowns.get_mut(out).unwrap().base = current.clone();
                    }
                }
                _ => {}
            }
            true
        });
    }

    let mut ready = Vec::new();
    for (id, mesh, chunk, surface, grass, detail, tag) in &changed {
        if chunk.prototype().is_some() {
            continue;
        }
        if !cache.objects.contains_key(&id) {
            if tag.is_some() {
                continue;
            }
            let base = if let Some(surface) = surface {
                if !surfaces.get(&surface.0).is_some_and(|s| matches!(s.alpha_mode(), AlphaMode::Opaque | AlphaMode::Mask(_))) {
                    continue;
                }
                Base::Prop(surface.0.clone())
            } else if let Some(grass) = grass {
                Base::Crown(grass.0.clone())
            } else {
                continue;
            };
            cache.objects.insert(
                id,
                Object { base, bounds: chunk.bounds, active: [None, None], prepared: HashMap::new(), pending: Vec::new() },
            );
            // 若第一次入镜已经在中远档，近档仍在本帧末尾被 Bevy 提取，须在提取之前登记。
            if let Some(d) = detail
                && d.levels.mesh[0].id() != mesh.id()
            {
                cache.register(id, d.levels.mesh[0].id(), 0, &meshes, &mut ready);
            }
        }
        select(cache, &mut commands, &meshes, &mut ready, id, id, mesh.id(), detail, false);
    }
    for (proxy, mesh, parent) in &shadows {
        let owner = parent.parent();
        if !cache.objects.contains_key(&owner) {
            continue;
        }
        let Ok(detail) = details.get(owner) else { continue };
        if detail.proxy != Some(proxy) {
            continue;
        }
        select(cache, &mut commands, &meshes, &mut ready, owner, proxy, mesh.id(), Some(detail), true);
    }

    for key in ready {
        let rows = cache.waiting.remove(&key).unwrap();
        // 纹理不可变，控制单张大小。分批时避免末尾产生单行空耗。
        let per_group = (4 * 1024 * 1024 / (52 * key.vertices)).clamp(2, 64);
        let mut rest = rows.as_slice();
        while !rest.is_empty() {
            let take = if rest.len() == per_group + 1 { rest.len() } else { per_group.min(rest.len()) };
            let (rows, next) = rest.split_at(take);
            rest = next;
            let extension = VertexTable { texture: images.add(table(rows)) };
            let paint = match &key.base {
                Base::Prop(base) => {
                    Paint::Prop(base.clone(), props.add(Props { base: surfaces.get(base).unwrap().clone(), extension }))
                }
                Base::Crown(base) => {
                    Paint::Crown(base.clone(), crowns.add(Crowns { base: plants.get(base).unwrap().clone(), extension }))
                }
            };
            let group = Arc::new(Group { mesh: meshes.add(shared_mesh(&key)), paint });
            cache.groups.push(Arc::downgrade(&group));
            for (i, candidate) in rows.iter().enumerate() {
                let obj = cache.objects.get_mut(&candidate.owner).unwrap();
                obj.pending.retain(|k| *k != key);
                let row = Row { first: (i * key.vertices) as u32, group: group.clone() };
                for (id, source) in obj.active.into_iter().flatten() {
                    if candidate.mesh == source {
                        obj.apply(&mut commands, id, &row);
                    }
                }
                // 非平移静态块各档的句柄只属于这个物件。原编号保留给 LOD 选择器，
                // 实际提交已切换为共享网格，不继续保留原来每实例独占的 GPU 网格。
                meshes.remove(candidate.mesh);
                obj.prepared.insert(candidate.mesh, row);
            }
        }
    }
}

fn select(
    cache: &mut Batches,
    commands: &mut Commands,
    meshes: &Assets<Mesh>,
    ready: &mut Vec<Arc<Topology>>,
    owner: Entity,
    id: Entity,
    mesh: AssetId<Mesh>,
    detail: Option<&Detail>,
    shadow: bool,
) {
    let obj = cache.objects.get_mut(&owner).unwrap();
    let pass = usize::from(shadow);
    let previous = obj.active[pass].and_then(|(_, raw)| obj.prepared.get(&raw));
    if previous.is_some_and(|row| row.group.mesh.id() == mesh) {
        return;
    }
    let restore = previous.is_some() || shadow;
    obj.active[pass] = Some((id, mesh));
    if let Some(row) = obj.prepared.get(&mesh) {
        obj.apply(commands, id, row);
        return;
    }
    // 阴影代理在主视图已经实例化时创建，须明确取得原材质。
    if restore {
        obj.original(commands, id);
    }
    let level = detail.and_then(|d| d.levels.mesh.iter().position(|h| h.id() == mesh)).unwrap_or(0);
    cache.register(owner, mesh, level, meshes, ready);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grass;
    fn prop(x: f32) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0., 0., 1.]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.3, 0.4]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.5, 0.6]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.1, 0.2, 0.9, 1.]; 3])
            .with_inserted_indices(Indices::U16(vec![0, 1, 2]))
    }

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Surface>>()
            .init_resource::<Assets<Grass>>()
            .init_resource::<Assets<Props>>()
            .init_resource::<Assets<Crowns>>()
            .add_systems(PostUpdate, batch);
        app
    }

    fn spawn<M: Material>(app: &mut App, x: f32, mat: Handle<M>) -> Entity {
        let chunk =
            LandscapeChunk::terrain(vec![0.; 1089].into(), [33, 33], Vec2::new(x, 0.), Vec2::splat(32.)).next().unwrap();
        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(prop(x));
        app.world_mut().spawn((chunk, Repeated, Mesh3d(mesh), MeshMaterial3d(mat))).id()
    }

    #[test]
    fn instance_rows_are_bit_exact_and_validate_topology() {
        let (_, _, row) = encode(&prop(42.)).unwrap();
        let vertex = [42f32, 0., 0., 0.3, 0.4, 0.5, 0.6, 0.1, 0.2, 0.9, 0., 0., 1.];
        assert_eq!(row[..52], vertex.map(f32::to_le_bytes).concat());
        let mut bad = prop(1.);
        bad.insert_indices(Indices::U16(vec![0, 1, 3]));
        assert!(encode(&bad).is_none());
        let mut translucent = prop(1.);
        translucent.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0., 0., 0., 0.75]; 3]);
        assert!(encode(&translucent).is_none());
    }

    #[test]
    fn streaming_instances_share_one_draw_and_restore_original_material_after_eviction() {
        let mut app = app();
        let mat = Surface::actor(default(), None, None, 0., false);
        let paint = app.world_mut().resource_mut::<Assets<Surface>>().add(mat.clone());
        let other = app.world_mut().resource_mut::<Assets<Surface>>().add(mat);
        let first = spawn(&mut app, 1., paint.clone());
        let unique = spawn(&mut app, 2., other);
        app.update();
        assert!(app.world().get::<MeshTag>(first).is_none());
        let second = spawn(&mut app, 42., paint.clone());
        app.update();
        app.update();
        let w = app.world();
        let tag = |id| w.get::<MeshTag>(id).unwrap().value;
        assert_eq!([tag(first), tag(second)], [0, 3]);
        assert_eq!(w.get::<Mesh3d>(first), w.get::<Mesh3d>(second));
        assert!(w.get::<MeshTag>(unique).is_none());
        let group = &w.get::<MeshMaterial3d<Props>>(first).unwrap().0;
        assert_eq!(group, &w.get::<MeshMaterial3d<Props>>(second).unwrap().0);
        let binding = &w.resource::<Assets<Props>>().get(group).unwrap().extension;
        let tex = w.resource::<Assets<Image>>().get(&binding.texture).unwrap();
        assert_eq!(tex.texture_descriptor.format, TextureFormat::Rgba32Uint);
        let pixels = tex.data.as_ref().unwrap();
        assert_eq!(&pixels[..156], &encode(&prop(1.)).unwrap().2);
        assert_eq!(&pixels[156..312], &encode(&prop(42.)).unwrap().2);
        app.world_mut().entity_mut(first).remove::<Mesh3d>();
        app.update();
        assert!(app.world().get::<MeshTag>(first).is_none());
        assert_eq!(app.world().get::<MeshMaterial3d<Surface>>(first).unwrap().0, paint);
        assert!(app.world().get::<MeshTag>(second).is_some());
    }

    #[test]
    fn crown_material_tracks_contacts_and_lod_restores_a_known_row() {
        let mut app = app();
        let crown = Grass::crown(default(), default(), None, -1., 0.5);
        let paint = app.world_mut().resource_mut::<Assets<Grass>>().add(crown);
        let first = spawn(&mut app, 0., paint.clone());
        let second = spawn(&mut app, 4., paint.clone());
        let near = app.world().get::<Mesh3d>(first).unwrap().clone();
        app.update();
        let group = app.world().get::<MeshMaterial3d<Crowns>>(first).unwrap().0.clone();
        let mut contacts = grass::Contacts::default();
        contacts.protect_view(Vec3::Y, false);
        contacts.update(&mut app.world_mut().resource_mut::<Assets<Grass>>(), 1. / 60., Vec3::ZERO, std::iter::empty());
        app.update();
        let w = app.world();
        assert_eq!(
            &w.resource::<Assets<Crowns>>().get(&group).unwrap().base,
            w.resource::<Assets<Grass>>().get(&paint).unwrap()
        );
        let alt = app.world_mut().resource_mut::<Assets<Mesh>>().add(prop(5.));
        app.world_mut().entity_mut(first).insert(Mesh3d(alt));
        app.update();
        assert!(app.world().get::<MeshMaterial3d<Grass>>(first).is_some());
        app.world_mut().entity_mut(first).insert(near);
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(first), app.world().get::<Mesh3d>(second));
        assert_eq!(app.world().get::<MeshMaterial3d<Crowns>>(first).unwrap().0, group);
    }
}
