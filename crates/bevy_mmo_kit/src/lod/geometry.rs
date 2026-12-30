//! 只重排已有顶点，完整保留贴图、光照、蒙皮属性和原始碰撞数据。
use super::{Kind, reduce::{ground, model}};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, VertexAttributeValues as Values},
    prelude::*,
    tasks::{ComputeTaskPool, ParallelSlice, TaskPool},
};

fn mesh_pool(shared: &TaskPool, jobs: usize) -> &TaskPool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use bevy::tasks::TaskPoolBuilder;
        use std::sync::OnceLock;

        static WORKERS: OnceLock<usize> = OnceLock::new();
        static POOL: OnceLock<TaskPool> = OnceLock::new();
        // 批量网格与 ECS 的短任务对线程数的需求不同。为渲染线程和并开的客户端保留一半调度余量。
        let workers = *WORKERS.get_or_init(|| {
            std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2))
        });
        if workers >= 2 * shared.thread_num() && jobs >= 2 * workers {
            return POOL.get_or_init(|| {
                info!("批量网格计算使用 {workers} 个工作线程");
                TaskPoolBuilder::new().num_threads(workers).thread_name("Mesh Compute".into()).build()
            });
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = jobs;
    shared
}

// 分配和回收实体仍由调用者按顺序提交。只有互不依赖的网格计算分发到线程池。
pub(super) fn map_jobs<T: Sync, R: Send + 'static>(
    jobs: &[T],
    build: impl Fn(&T) -> R + Send + Sync,
) -> Vec<R> {
    if jobs.len() > 1 && let Some(shared) = ComputeTaskPool::try_get() {
        let pool = mesh_pool(shared, jobs.len());
        if pool.thread_num() > 1 {
            // 分区的顶点数差异较大。多留一批任务，让空闲工作线程接手剩余分区。
            let batch = jobs.len().div_ceil(2 * pool.thread_num());
            return jobs.par_chunk_map(pool, batch, |_, chunk| {
                chunk.iter().map(&build).collect::<Vec<_>>()
            }).into_iter().flatten().collect();
        }
    }
    jobs.iter().map(build).collect()
}

pub(super) fn levels(mesh: &Mesh, kind: Kind, extent: f32) -> [Option<Mesh>; 2] {
    let Ok(Values::Float32x3(pos)) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION) else { return [None, None] };
    let Some(indices) = mesh.indices() else { return [None, None] };
    let original: Vec<u32> = indices.iter().map(|i| i as u32).collect();
    if original.is_empty() {
        return [None, None];
    }
    let mut last = original.len();
    [false, true].map(|far| {
        let ids = match kind {
            Kind::Ground | Kind::CompactGround => ground(pos, far, kind == Kind::CompactGround),
            Kind::Grass | Kind::CompactGrass => {
                let Some(Values::Float32x2(roots)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { return None };
                grass(&original, roots, far, kind == Kind::CompactGrass)
            }
            Kind::Actor | Kind::Prop | Kind::Crown | Kind::CompactCrown => {
                // 二次误差按包围盒归一化。限制大合批中的绝对误差，避免远景屋檐明显变形。
                let error = match kind {
                    Kind::Actor => 0.009,
                    Kind::Crown | Kind::CompactCrown => 0.08,
                    _ => 0.035,
                };
                model(pos, &original, extent, error, kind == Kind::CompactCrown, far)
            }
        };
        if ids.is_empty() || ids.len() * 100 > last * 94 {
            return None;
        }
        last = ids.len();
        indexed(mesh, ids)
    })
}

pub(super) fn indexed(mesh: &Mesh, mut ids: Vec<u32>) -> Option<Mesh> {
    if ids.is_empty() { return None; }
    let mut remap = vec![u32::MAX; mesh.count_vertices()];
    let mut used = Vec::new();
    for id in &mut ids {
        let v = &mut remap[*id as usize];
        if *v == u32::MAX {
            *v = used.len() as u32;
            used.push(*id as usize);
        }
        *id = *v;
    }
    let mut out = Mesh::new(mesh.primitive_topology(), RenderAssetUsages::RENDER_WORLD);
    macro_rules! gather {
        ($values:expr, $format:ident) => {
            Values::$format(used.iter().map(|&i| $values[i]).collect())
        };
    }
    for (attr, values) in mesh.attributes() {
        let data = match values {
            Values::Float32x2(v) => gather!(v, Float32x2),
            Values::Float32x3(v) => gather!(v, Float32x3),
            Values::Float32x4(v) => gather!(v, Float32x4),
            Values::Unorm8x4(v) => gather!(v, Unorm8x4),
            Values::Uint8x4(v) => gather!(v, Uint8x4),
            Values::Uint16x4(v) => gather!(v, Uint16x4),
            _ => return None,
        };
        out.insert_attribute(attr.clone(), data);
    }
    out.insert_indices(Indices::U32(ids));
    out.compress_indices();
    // 使用原始关节边界，避免切档改变可见性。
    out.set_skinned_mesh_bounds(mesh.skinned_mesh_bounds().cloned());
    Some(out)
}

// 宽叶草由两扇各六点组成。去掉腰部，保留两边根部、叶尖、整套 UV 和风参数。
// 交叉草与公告板按原根部位置稳定抽稀，近景和稀疏小批始终保留全部落点。
fn grass(ids: &[u32], roots: &[[f32; 2]], far: bool, compact: bool) -> Vec<u32> {
    let tuft = ids.get(2) == Some(&3);
    let stride = if tuft { 24 } else { 6 };
    let mut out = Vec::with_capacity(ids.len());
    let first = roots[ids[0] as usize];
    let discard = match (compact, far) {
        (true, true) => 11,
        (true, false) => 5,
        (false, true) => 6,
        (false, false) => 2,
    };
    for face in ids.chunks_exact(stride) {
        let i = face[0];
        let root = roots[i as usize];
        // 两个交叉面使用同一个种子。保留第一簇，确保单株花草不会整个消失。
        let hash = root[0].to_bits().wrapping_mul(0x9e3779b9) ^ root[1].to_bits().wrapping_mul(0x85ebca6b);
        if root != first && ids.len() >= 96 && hash >> 28 < discard {
            continue;
        }
        if tuft {
            for j in [i, i + 6] {
                out.extend([j, j + 1, j + 5, j, j + 5, j + 4]);
            }
        } else {
            out.extend_from_slice(face);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grass::{self, Shape};

    #[test]
    fn level_edges_winding_area_and_cliff() {
        for (nx, nz) in [(33, 33), (65, 65), (10, 15)] {
            let mut pos: Vec<_> = (0..nx * nz).map(|i| [(i / nz) as f32, 0., -((i % nz) as f32)]).collect();
            pos[3 * nz + 2][1] = 10.;
            for (compact, far) in [(false, false), (false, true), (true, false), (true, true)] {
                let ids = ground(&pos, far, compact);
                assert!(ids.len() < 6 * (nx - 1) * (nz - 1));
                assert!(ids.contains(&((3 * nz + 2) as u32)));
                let mut area = 0.;
                let mut edges = std::collections::BTreeMap::new();
                for face in ids.chunks_exact(3) {
                    let [a, b, c] = [face[0], face[1], face[2]].map(|v| Vec3::from(pos[v as usize]));
                    let y = (b - a).cross(c - a).y;
                    assert!(y > 0.);
                    area += y * 0.5;
                    for i in 0..3 {
                        let (a, b) = (face[i], face[(i + 1) % 3]);
                        *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                    }
                }
                assert_eq!(area, ((nx - 1) * (nz - 1)) as f32);
                for ((a, b), n) in edges {
                    let (a, b) = (a as usize, b as usize);
                    let border = (b == a + 1 && (a / nz == 0 || a / nz == nx - 1)) || (b == a + nz && (a % nz == 0 || a % nz == nz - 1));
                    assert_eq!(n, if border { 1 } else { 2 });
                }
            }
        }
    }

    #[test]
    fn compact_ground_retains_a_small_fraction_of_flat_distant_triangles() {
        let pos: Vec<_> = (0..65 * 65).map(|i| [(i / 65) as f32, 0., -((i % 65) as f32)]).collect();
        assert!(ground(&pos, true, true).len() / 3 < 512);
        assert_eq!(ground(&pos, true, false).len() / 3, 2048);
    }

    #[test]
    fn skinned_levels_keep_bone_ids_weights_and_uv_together() {
        let mut ids = Vec::new();
        let mut positions = Vec::new();
        let mut uv = Vec::new();
        let mut bones = Vec::new();
        let mut weights = Vec::new();
        for x in 0..17 {
            for z in 0..17 {
                let i = x * 17 + z;
                positions.push([x as f32 * 0.05, 0., z as f32 * 0.05]);
                uv.push([x as f32 / 16., z as f32 / 16.]);
                bones.push([(x / 6) as u16, 3, 0, 0]);
                let w = z as f32 / 16.;
                weights.push([w, 1. - w, 0., 0.]);
                if x < 16 && z < 16 {
                    ids.extend([i, i + 1, i + 17, i + 17, i + 1, i + 18]);
                }
            }
        }
        let source = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv.clone())
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, Values::Uint16x4(bones.clone()))
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights.clone())
            .with_inserted_indices(Indices::U32(ids))
            .with_generated_skinned_mesh_bounds()
            .unwrap();
        for level in levels(&source, Kind::Actor, 0.8).map(Option::unwrap) {
            assert_eq!(source.skinned_mesh_bounds(), level.skinned_mesh_bounds());
            let Values::Float32x3(pos) = level.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() else { unreachable!() };
            let Values::Float32x2(tex) = level.attribute(Mesh::ATTRIBUTE_UV_0).unwrap() else { unreachable!() };
            let Values::Uint16x4(joints) = level.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).unwrap() else { unreachable!() };
            let Values::Float32x4(influence) = level.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT).unwrap() else { unreachable!() };
            for i in level.indices().unwrap().iter() {
                let old = positions.iter().position(|p| p == &pos[i]).unwrap();
                assert_eq!((tex[i], joints[i], influence[i]), (uv[old], bones[old], weights[old]));
            }
        }
    }

    #[test]
    fn grass_preserves_complete_stems_and_uv() {
        for shape in [Shape::Tuft, Shape::Cross, Shape::Billboard] {
            let source =
                grass::mesh((0..128).map(|i| [i as f32, 0., 0., 0.125, 0., 1., 1., 1., 1.]), Vec2::ZERO, Vec2::splat(128.), shape, |_| 0.);
            let [a, b] = levels(&source, Kind::Grass, 128.).map(Option::unwrap);
            assert!(source.count_vertices() > a.count_vertices() && a.count_vertices() > b.count_vertices());
            for level in [a, b] {
                let planes = if shape == Shape::Billboard { 1 } else { 2 };
                let Values::Float32x2(roots) = level.attribute(Mesh::ATTRIBUTE_UV_1).unwrap() else { unreachable!() };
                assert!(roots.chunks(4 * planes).all(|v| v.len() == 4 * planes && v.iter().all(|r| r == &v[0])));
                assert_eq!(level.indices().unwrap().len(), roots.len() / 4 * 6);
            }
        }
    }
}
