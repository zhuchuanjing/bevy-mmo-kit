//! 高度按 x * nz + z 存放，原场景正 Z 对应 Bevy 负 Z。
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    shader::ShaderRef,
};
const CHUNK_GRID: usize = 32;

// 两种地表材质共用预览开关，基准未通过时仍使用验收过的地表。
pub fn detail_preview() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        matches!(std::env::var("BEVY_MMO_TERRAIN_DETAIL").as_deref(), Ok("1" | "2"))
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Reflect::get(&js_sys::global(), &"bevyMmoTerrainDetail".into())
            .is_ok_and(|value| value.as_bool() == Some(true) || value.as_f64() == Some(2.))
    }
}

fn warp_preview() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("BEVY_MMO_TERRAIN_DETAIL").as_deref() == Ok("2")
    }
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Reflect::get(&js_sys::global(), &"bevyMmoTerrainDetail".into())
            .is_ok_and(|value| value.as_f64() == Some(2.))
    }
}

pub fn surface_shader() -> ShaderRef {
    let paths = crate::shaders::paths();
    if warp_preview() { paths.terrain_warp }
    else if detail_preview() { paths.terrain_detail }
    else { paths.terrain }.into()
}

pub fn chunks(h: &[f32], grid: [usize; 2], origin: Vec2, size: Vec2) -> impl Iterator<Item = Mesh> + '_ {
    tiles(h, grid, origin, size).map(move |tile| tile.build(h))
}

pub(crate) struct Tile {
    grid: [usize; 2],
    origin: Vec2,
    size: Vec2,
    start: [usize; 2],
    span: usize,
    warp: Option<std::sync::Arc<Vec<Vec2>>>,
}

impl Tile {
    pub(crate) fn build(&self, h: &[f32]) -> Mesh {
        chunk(h, self.grid, self.origin, self.size, self.start, self.span, self.warp.as_deref().map(Vec::as_slice))
    }
    pub(crate) fn bounds(&self, h: &[f32]) -> bevy::camera::primitives::Aabb {
        let [nx, nz] = self.grid;
        let [x, z] = self.start;
        let end = [(x + self.span).min(nx - 1), (z + self.span).min(nz - 1)];
        let step = self.size / Vec2::new((nx - 1) as f32, (nz - 1) as f32);
        let lo = self.origin + step * Vec2::new(x as f32, z as f32);
        let hi = self.origin + step * Vec2::new(end[0] as f32, end[1] as f32);
        let mut bottom = f32::INFINITY;
        let mut top = f32::NEG_INFINITY;
        for i in x..=end[0] {
            for &y in &h[i * nz + z..=i * nz + end[1]] {
                bottom = bottom.min(y);
                top = top.max(y);
            }
        }
        bevy::camera::primitives::Aabb::from_min_max(Vec3::new(lo.x, bottom, -hi.y), Vec3::new(hi.x, top, -lo.y))
    }
}

pub(crate) fn tiles(h: &[f32], grid: [usize; 2], origin: Vec2, size: Vec2) -> impl Iterator<Item = Tile> + use<> {
    let [nx, nz] = grid;
    assert!(nx >= 2 && nz >= 2 && nx.checked_mul(nz) == Some(h.len()), "地形网格 {nx}×{nz} 与 {} 个高度不符", h.len());
    assert!(origin.is_finite() && size.is_finite() && size.min_element() > 0., "地形原点 {origin} 或范围 {size} 无效");
    let chunk_grid = if crate::batch::terrain_enabled() { 2 * CHUNK_GRID } else { CHUNK_GRID };
    let count_z = (nz - 1).div_ceil(chunk_grid);
    let count_x = (nx - 1).div_ceil(chunk_grid);
    let warp = warp_preview().then(|| slope_offsets(h, grid, size / Vec2::new((nx - 1) as f32, (nz - 1) as f32))).map(std::sync::Arc::new);
    (0..count_x * count_z).map(move |i| {
        Tile { grid, origin, size, start: [i / count_z * chunk_grid, i % count_z * chunk_grid], span: chunk_grid, warp: warp.clone() }
    })
}

// 将斜面上较长的边积分为连续 UV。低幅回拉将变形留在坡面附近，平地保留原有铺贴比例。
fn slope_offsets(heights: &[f32], [nx, nz]: [usize; 2], step: Vec2) -> Vec<Vec2> {
    let mut stretch = vec![Vec2::ZERO; heights.len()];
    for x in 0..nx {
        for z in 0..nz {
            let west = x.saturating_sub(1);
            let east = (x + 1).min(nx - 1);
            let north = z.saturating_sub(1);
            let south = (z + 1).min(nz - 1);
            let gradient = Vec2::new(
                (heights[east * nz + z] - heights[west * nz + z]) / ((east - west) as f32 * step.x),
                (heights[x * nz + north] - heights[x * nz + south]) / ((south - north) as f32 * step.y),
            );
            let length = (1. + gradient.length_squared()).sqrt();
            let side = ((0.90 - length.recip()) / (0.90 - 0.76)).clamp(0., 1.);
            stretch[x * nz + z] = gradient * (side * side * (3. - 2. * side) / (1. + length));
        }
    }
    let weight = 1. / (step * step);
    let mut source = vec![Vec2::ZERO; heights.len()];
    for x in 0..nx {
        for z in 0..nz {
            let i = x * nz + z;
            let east = (x + 1 < nx).then_some((i + nz, weight.x));
            let south = (z + 1 < nz).then_some((i + 1, weight.y));
            for (j, scale) in [east, south].into_iter().flatten() {
                let change = (stretch[i] + stretch[j]) * (0.5 * scale * (heights[j] - heights[i]));
                source[i] -= change;
                source[j] += change;
            }
        }
    }
    let mut result = vec![Vec2::ZERO; heights.len()];
    let mut next = result.clone();
    let diagonal = (2. * (weight.x + weight.y) + 1. / (12. * 12.)).recip();
    for _ in 0..72 {
        for x in 0..nx {
            for z in 0..nz {
                let i = x * nz + z;
                let sides = result[x.saturating_sub(1) * nz + z] + result[(x + 1).min(nx - 1) * nz + z];
                let ends = result[x * nz + z.saturating_sub(1)] + result[x * nz + (z + 1).min(nz - 1)];
                next[i] = (source[i] + sides * weight.x + ends * weight.y) * diagonal;
            }
        }
        std::mem::swap(&mut result, &mut next);
    }
    // 约束两轴的压缩和剪切，使每个三角面 UV 行列式保持为正。极陡崖壁不会把邻近纹理翻转。
    next.copy_from_slice(&result);
    bound_slope_axis(&mut result, &mut next, nx, nz, nz, 1, Vec2::new(8., 0.44) * step.x, Vec2::new(0.43, 0.44) * step.x);
    bound_slope_axis(&mut result, &mut next, nz, nx, 1, nz, Vec2::new(0.44, 0.43) * step.y, Vec2::new(0.44, 8.) * step.y);
    for (low, high) in result.iter_mut().zip(next) {
        *low = (*low + high) * 0.5;
    }
    result
}

fn bound_slope_axis(low: &mut [Vec2], high: &mut [Vec2], length: usize, lanes: usize, stride: usize, lane_stride: usize, forward: Vec2, backward: Vec2) {
    // 正反向求上下包络，两轴都限制后取平均，保留坡面附近可用的形变。
    for lane in 0..lanes {
        let first = lane * lane_stride;
        for i in 1..length {
            let p = first + i * stride;
            low[p] = low[p].min(low[p - stride] + forward);
            high[p] = high[p].max(high[p - stride] - backward);
        }
        for i in (0..length - 1).rev() {
            let p = first + i * stride;
            low[p] = low[p].min(low[p + stride] + backward);
            high[p] = high[p].max(high[p + stride] - forward);
        }
    }
}

fn chunk(h: &[f32], [nx, nz]: [usize; 2], origin: Vec2, size: Vec2, [x0, z0]: [usize; 2], chunk_grid: usize, warp: Option<&[Vec2]>) -> Mesh {
    let mut v = Vec::new();
    let mut normals = Vec::new();
    let mut uv = Vec::new();
    let mut ix = Vec::new();
    let dx = size.x / (nx - 1) as f32;
    let dz = size.y / (nz - 1) as f32;
    let x1 = (x0 + chunk_grid).min(nx - 1);
    let z1 = (z0 + chunk_grid).min(nz - 1);
    let row = (z1 - z0 + 1) as u32;
    for x in x0..=x1 {
        for z in z0..=z1 {
            let i = v.len() as u32;
            v.push([origin.x + x as f32 * dx, h[x * nz + z], -(origin.y + z as f32 * dz)]);
            // 从完整高度场取中心差分，使相邻分块边界共用相同法线。
            let sx = h[x.saturating_sub(1) * nz + z] - h[(x + 1).min(nx - 1) * nz + z];
            let sz = h[x * nz + (z + 1).min(nz - 1)] - h[x * nz + z.saturating_sub(1)];
            normals.push(Vec3::new(sx, 2. * dx, sz * (dx / dz)).normalize().to_array());
            uv.push([x as f32 / (nx - 1) as f32, 1. - z as f32 / (nz - 1) as f32]);
            if x < x1 && z < z1 {
                let j = i + row;
                ix.extend([i, j, i + 1, j, j + 1, i + 1]);
            }
        }
    }
    // 合并四块时沿用同一套高度、法线、UV 和三角形。65×65 个顶点仍能用 16 位索引。
    let indices = if chunk_grid > CHUNK_GRID {
        Indices::U16(ix.into_iter().map(|index| index as u16).collect())
    } else {
        Indices::U32(ix)
    };
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, v)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(indices);
    if let Some(warp) = warp {
        let coordinates: Vec<[f32; 2]> = (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| {
            let position = Vec2::new(origin.x + x as f32 * dx, -(origin.y + z as f32 * dz));
            (position + warp[x * nz + z]).to_array()
        })).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, coordinates);
    }
    mesh
}

/// 按网格位置取地形高度，`point` 以格为单位。两轴各取相邻两格做三角面插值，越界时夹到边缘。
pub fn height(h: &[f32], [nx, nz]: [usize; 2], point: Vec2) -> f32 {
    let q = point.clamp(Vec2::ZERO, Vec2::new((nx - 1) as f32, (nz - 1) as f32));
    let x = (q.x as usize).min(nx - 2);
    let z = (q.y as usize).min(nz - 2);
    let f = q - Vec2::new(x as f32, z as f32);
    let i = x * nz + z;
    let sum = f.x + f.y;
    h[i] * (1. - sum).max(0.) + h[i + nz] * f.x.min(1. - f.y) + h[i + 1] * f.y.min(1. - f.x) + h[i + nz + 1] * (sum - 1.).max(0.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn slope_uvs_keep_their_orientation_on_steep_ridges() {
        let side = 65;
        let step = Vec2::new(1.4, 2.1);
        let heights: Vec<_> = (0..side * side).map(|i| {
            let x = (i / side) as i32;
            let z = (i % side) as i32;
            let ridge = (x - 30 - z / 3).abs();
            (8 - ridge).max(0) as f32 * 8. + ((x * 7 + z * 5) % 6) as f32
        }).collect();
        let warp = slope_offsets(&heights, [side, side], step);
        let uv = |x: usize, z: usize| Vec2::new(x as f32 * step.x, -(z as f32) * step.y) + warp[x * side + z];
        for x in 0..side - 1 {
            for z in 0..side - 1 {
                let [a, b, c, d] = [uv(x, z), uv(x + 1, z), uv(x, z + 1), uv(x + 1, z + 1)];
                assert!((b - a).perp_dot(a - c) > 0. && (d - c).perp_dot(b - d) > 0.);
            }
        }
        assert!(slope_offsets(&[8.; 16], [4, 4], step).into_iter().all(|offset| offset == Vec2::ZERO));
    }

    #[test]
    fn height_interpolates_inside_a_cell_and_clamps_outside() {
        // 两格宽一格高：左格从 0 升到 10，右格保持 10。
        let heights = [0., 10., 10., 10.];
        assert_eq!(height(&heights, [2, 2], Vec2::new(0.5, 0.)), 5.);
        assert_eq!(height(&heights, [2, 2], Vec2::new(1., 1.)), 10.);
        assert_eq!(height(&heights, [2, 2], Vec2::new(9., -3.)), 10.);
        assert_eq!(height(&heights, [2, 2], Vec2::new(-1., -1.)), 0.);
    }

    #[test]
    fn border_of_partial_chunk_matches_neighbors() {
        let heights: Vec<_> = (0..34 * 3).map(|i| (i * i % 53) as f32).collect();
        let meshes: Vec<_> = chunks(&heights, [34, 3], Vec2::new(7., 11.), Vec2::new(66., 8.)).collect();
        assert_eq!(meshes.len(), 2);
        let last = &meshes[1];
        assert_eq!(last.count_vertices(), 6);
        assert_eq!(last.indices().unwrap().iter().collect::<Vec<_>>(), [0, 3, 1, 3, 4, 1, 1, 4, 2, 4, 5, 2]);
        for (key, stride) in [(Mesh::ATTRIBUTE_POSITION, 12), (Mesh::ATTRIBUTE_NORMAL, 12), (Mesh::ATTRIBUTE_UV_0, 8)] {
            let left = meshes[0].attribute(key).unwrap().get_bytes();
            let right = last.attribute(key).unwrap().get_bytes();
            assert_eq!(&left[left.len() - 3 * stride..], &right[..3 * stride]);
        }
        let Some(VertexAttributeValues::Float32x3(positions)) = last.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("缺少地形顶点") };
        let Some(VertexAttributeValues::Float32x2(uv)) = last.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!("缺少地形 UV") };
        assert_eq!(positions[5], [73., heights[101], -19.]);
        assert_eq!(uv[5], [1., 0.]);
    }
}
