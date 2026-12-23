//! 只重排已有顶点，完整保留贴图、光照、蒙皮属性和原始碰撞数据。
use super::{COMPACT_GEOMETRY, Kind};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, VertexAttributeValues as Values},
    prelude::*,
};
use std::collections::HashMap;

pub(super) fn levels(mesh: &Mesh, kind: Kind, extent: f32) -> [Option<Mesh>; 2] {
    let Ok(Values::Float32x3(pos)) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION) else { return [None, None] };
    let Some(indices) = mesh.indices() else { return [None, None] };
    let original: Vec<u32> = indices.iter().map(|i| i as u32).collect();
    if original.is_empty() {
        return [None, None];
    }
    let crown = (kind == Kind::Crown && original.len() >= 96).then(|| CrownPieces::new(&original, pos));
    let mut last = original.len();
    [false, true].map(|far| {
        let make_indices = || match kind {
            Kind::Ground => ground(pos, far, COMPACT_GEOMETRY),
            Kind::Grass => {
                match mesh.attribute(Mesh::ATTRIBUTE_UV_1) {
                    Some(Values::Float32x2(roots)) => grass(&original, roots, far, COMPACT_GEOMETRY),
                    _ => Vec::new(),
                }
            }
            Kind::Actor | Kind::Prop | Kind::Crown => {
                if original.len() < 96 || extent <= 0. {
                    return Vec::new();
                }
                // 二次误差按包围盒归一化。限制大合批中的绝对误差，避免远景屋檐明显变形。
                let (error, percent) = if COMPACT_GEOMETRY {
                    let error = match kind {
                        Kind::Actor => 0.018,
                        Kind::Crown => 0.18,
                        _ => 0.11,
                    };
                    (error * if far { 2.5 } else { 1. }, if far { 16 } else { 42 })
                } else {
                    let error = match kind {
                        Kind::Actor => 0.009,
                        Kind::Crown => 0.08,
                        _ => 0.035,
                    };
                    (error * if far { 2.5 } else { 1. }, if far { 35 } else { 65 })
                };
                let mut out = vec![0; original.len()];
                let target = original.len() / 3 * percent / 100 * 3;
                let n = meshopt_rs::simplify::simplify(&mut out, &original, pos, target, error / extent);
                out.truncate(n);
                out
            }
        };
        let mut ids = crown.as_ref().and_then(|pieces| pieces.sparse(far)).unwrap_or_else(make_indices);
        if ids.is_empty() || ids.len() * 100 > last * 94 {
            return None;
        }
        last = ids.len();
        let mut remap = vec![u32::MAX; pos.len()];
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
    })
}

/// 树冠的大量叶片是独立卡片，通常没有可供折叠的内部边。按整组去除密集重叠叶片。
struct CrownPieces<'a> {
    indices: &'a [u32],
    pieces: Vec<usize>,
    bounds: Vec<(Vec3, Vec3)>,
    faces: Vec<usize>,
}

impl<'a> CrownPieces<'a> {
    fn new(indices: &'a [u32], positions: &[[f32; 3]]) -> Self {
        let mut parent: Vec<_> = (0..positions.len()).collect();
        for face in indices.chunks_exact(3) {
            let a = piece_root(&mut parent, face[0] as usize);
            for &vertex in &face[1..] {
                let b = piece_root(&mut parent, vertex as usize);
                parent[b] = a;
            }
        }
        let mut faces = vec![0; positions.len()];
        let mut bounds = vec![(Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)); positions.len()];
        let pieces = indices.chunks_exact(3).map(|triangle| {
            let root = piece_root(&mut parent, triangle[0] as usize);
            faces[root] += 1;
            let (lo, hi) = &mut bounds[root];
            for &vertex in triangle {
                let p = Vec3::from(positions[vertex as usize]);
                *lo = lo.min(p);
                *hi = hi.max(p);
            }
            root
        }).collect();
        Self { indices, pieces, bounds, faces }
    }

    fn sparse(&self, far: bool) -> Option<Vec<u32>> {
        let cell = if COMPACT_GEOMETRY { 1.25 } else { 0.85 };
        let cell = if far { 2. * cell } else { cell };
        let mut winners = HashMap::new();
        let mut kept = vec![true; self.faces.len()];
        for (root, (&count, &(lo, hi))) in self.faces.iter().zip(&self.bounds).enumerate() {
            let span = hi - lo;
            // 连续枝片、较大的轮廓面、独处的小簇维持原网格。
            if count == 0 || count > 8 || span.max_element() > 4. {
                continue;
            }
            let key = ((lo + hi) / (2. * cell)).floor().as_ivec3();
            let size = span.length_squared();
            let winner = winners.entry(key).or_insert((root, size));
            if root == winner.0 {
                continue;
            }
            if size > winner.1 {
                kept[winner.0] = false;
                *winner = (root, size);
            } else {
                kept[root] = false;
            }
        }
        let count: usize = self.faces.iter().zip(&kept).filter_map(|(&n, &keep)| keep.then_some(n)).sum();
        if count * 300 > self.indices.len() * 94 {
            return None;
        }
        let mut out = Vec::with_capacity(count * 3);
        for (&root, triangle) in self.pieces.iter().zip(self.indices.chunks_exact(3)) {
            if kept[root] {
                out.extend_from_slice(triangle);
            }
        }
        Some(out)
    }
}

fn piece_root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

#[cfg(test)]
#[test]
fn crowded_crown_keeps_whole_cards_and_isolated_foliage() {
    let positions = [
        [0.05, 0.15, 0.1], [0.55, 0.15, 0.1], [0.05, 0.65, 0.1], [0.55, 0.65, 0.1],
        [0.18, 0.22, 0.2], [0.42, 0.22, 0.2], [0.18, 0.46, 0.2], [0.42, 0.46, 0.2],
        [5.05, 0.15, 0.1], [5.55, 0.15, 0.1], [5.05, 0.65, 0.1], [5.55, 0.65, 0.1],
    ];
    let faces = [0, 1, 2, 1, 3, 2, 4, 5, 6, 5, 7, 6, 8, 9, 10, 9, 11, 10];
    let pieces = CrownPieces::new(&faces, &positions);
    for far in [false, true] {
        assert_eq!(pieces.sparse(far).unwrap(), [0, 1, 2, 1, 3, 2, 8, 9, 10, 9, 11, 10]);
    }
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

// 每块四边保留全部采样点，任意相邻档位都共享完整边。扇面偏差过大的区域继续细分。
fn ground(pos: &[[f32; 3]], far: bool, compact: bool) -> Vec<u32> {
    let row = pos.iter().take_while(|p| p[0] == pos[0][0]).count();
    if row < 2 || !pos.len().is_multiple_of(row) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let (nx, nz) = (pos.len() / row - 1, row - 1);
    if compact {
        let (step, error) = if far { (8, 1.2) } else { (4, 0.65) };
        if nx.is_multiple_of(step) && nz.is_multiple_of(step) {
            return compact_ground(pos, row, nx, nz, step, error);
        }
    }
    let (width, error) = if far { (8, 0.105) } else { (4, 0.045) };
    for x in (0..nx).step_by(width) {
        for z in (0..nz).step_by(width) {
            let (w, h) = (width.min(nx - x), width.min(nz - z));
            tile(&mut out, pos, row, x * row + z, w, h, error);
        }
    }
    out
}

// 先按高度误差细分，再共同使用每条边上的节点。块外沿保留所有点，切档处也不会开裂。
fn compact_ground(pos: &[[f32; 3]], row: usize, nx: usize, nz: usize, step: usize, error: f32) -> Vec<u32> {
    let index = |x, z| x * row + z;
    let mut corners = vec![false; pos.len()];
    for x in 0..=nx {
        corners[index(x, 0)] = true;
        corners[index(x, nz)] = true;
    }
    for z in 0..=nz {
        corners[index(0, z)] = true;
        corners[index(nx, z)] = true;
    }
    let mut leaves = Vec::new();
    for x in (0..nx).step_by(step) {
        for z in (0..nz).step_by(step) {
            split_ground(pos, row, [x, z, step], error, &mut corners, &mut leaves);
        }
    }

    let mut out = Vec::new();
    let mut ring = Vec::with_capacity(4 * step);
    for [x, z, span] in leaves {
        ring.clear();
        for edge in 0..4 {
            for t in 0..span {
                let i = match edge {
                    0 => index(x + t, z),
                    1 => index(x + span, z + t),
                    2 => index(x + span - t, z + span),
                    _ => index(x, z + span - t),
                };
                if corners[i] {
                    ring.push(i as u32);
                }
            }
        }
        if ring.len() == 4 {
            let [a, b, d, c] = [ring[0], ring[1], ring[2], ring[3]];
            out.extend([a, b, c, b, d, c]);
        } else {
            let mid = index(x + span / 2, z + span / 2) as u32;
            for i in 0..ring.len() {
                out.extend([mid, ring[i], ring[(i + 1) % ring.len()]]);
            }
        }
    }
    out
}

fn split_ground(pos: &[[f32; 3]], row: usize, tile: [usize; 3], error: f32, corners: &mut [bool], leaves: &mut Vec<[usize; 3]>) {
    let [x, z, span] = tile;
    let index = |a, b| (x + a) * row + z + b;
    let a = pos[index(0, 0)][1];
    let b = pos[index(span, 0)][1];
    let c = pos[index(0, span)][1];
    let d = pos[index(span, span)][1];
    let flat = span == 1 || (0..=span).all(|i| {
        (0..=span).all(|j| {
            let u = i as f32 / span as f32;
            let v = j as f32 / span as f32;
            let height = if i + j <= span {
                a + (b - a) * u + (c - a) * v
            } else {
                d + (c - d) * (1. - u) + (b - d) * (1. - v)
            };
            (pos[index(i, j)][1] - height).abs() <= error
        })
    });
    if !flat {
        let half = span / 2;
        for i in [0, half] {
            for j in [0, half] {
                split_ground(pos, row, [x + i, z + j, half], error, corners, leaves);
            }
        }
        return;
    }
    corners[index(0, 0)] = true;
    corners[index(span, 0)] = true;
    corners[index(0, span)] = true;
    corners[index(span, span)] = true;
    leaves.push(tile);
}

fn tile(out: &mut Vec<u32>, pos: &[[f32; 3]], row: usize, base: usize, w: usize, h: usize, error: f32) {
    let id = |x: usize, z: usize| base + x * row + z;
    if w == h && matches!(w, 4 | 8) {
        let c = w / 2;
        let center = id(c, c);
        let perimeter = |i: usize| match (i / w, i % w) {
            (0, t) => id(t, 0),
            (1, t) => id(w, t),
            (2, t) => id(w - t, w),
            (_, t) => id(0, w - t),
        };
        let y = |i: usize| pos[i][1];
        let flat = (1..w).all(|x| {
            (1..w).all(|z| {
                let dx = x as isize - c as isize;
                let dz = z as isize - c as isize;
                let r = dx.abs().max(dz.abs());
                if r == 0 {
                    return true;
                }
                let t = if -dz == r {
                    r + dx
                } else if dx == r {
                    3 * r + dz
                } else if dz == r {
                    5 * r - dx
                } else {
                    7 * r - dz
                };
                let s = t as f32 * c as f32 / r as f32;
                let j = s as usize;
                let edge = y(perimeter(j)).lerp(y(perimeter((j + 1) % (4 * w))), s.fract());
                (y(center).lerp(edge, r as f32 / c as f32) - y(id(x, z))).abs() <= error
            })
        });
        if flat {
            for j in 0..4 * w {
                out.extend([center as u32, perimeter(j) as u32, perimeter((j + 1) % (4 * w)) as u32]);
            }
            return;
        }
        if w == 8 {
            for i in [0, 4] {
                for j in [0, 4] {
                    tile(out, pos, row, id(i, j), 4, 4, error);
                }
            }
            return;
        }
    }
    for x in 0..w {
        for z in 0..h {
            let i = id(x, z) as u32;
            let j = i + row as u32;
            out.extend([i, j, i + 1, j, j + 1, i + 1]);
        }
    }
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
