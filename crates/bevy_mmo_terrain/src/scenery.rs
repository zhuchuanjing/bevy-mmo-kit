//! 场景合批中的顶点已经是世界坐标。每批带一段批头，紧跟本批局部索引。
pub(crate) mod packed;
pub mod pages;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

/// 当前批头长度：顶点步长、标志、位置原点与步长、两组 UV 与顶点色的最小值和步长。
pub const HEADER: usize = 80;
/// 上一版批头长度：顶点步长、保留位、顶点色逐通道最小值与步长。
pub const V2_HEADER: usize = 32;
/// 上一版顶点步长：位置 3 个 f32、两组 UV 各 2 个 f32、顶点色 3 个 u16。
pub const V2_STRIDE: usize = 34;
/// 当前顶点步长：位置 u16[3]、两组 UV 各 u16[2]、顶点色 u16[3]。
pub const STRIDE: usize = 20;
/// 位置保留 f32 时的顶点步长。
pub const STRIDE_FLOAT: usize = 26;
/// 批头标志位：索引为 u16。
const INDEX16: u32 = 2;

/// 从批头前 8 字节读出批头长度、顶点步长和索引字节数。
fn layout(head: &[u8]) -> Result<(usize, usize, usize), String> {
    let stride = u32::from_le_bytes(head[0..4].try_into().unwrap()) as usize;
    if stride == V2_STRIDE {
        return Ok((V2_HEADER, stride, 4));
    }
    if stride != STRIDE && stride != STRIDE_FLOAT {
        return Err(format!("scenery.bin 顶点步长 {stride} 不受支持"));
    }
    let flags = u32::from_le_bytes(head[4..8].try_into().unwrap());
    Ok((HEADER, stride, if flags & INDEX16 != 0 { 2 } else { 4 }))
}

pub fn mesh(bytes: &mut &[u8], vertices: usize, indices: usize) -> Result<Mesh, String> {
    decode(bytes,vertices,indices,false)
}

pub(crate) fn decode(bytes: &mut &[u8], vertices: usize, indices: usize, compact: bool) -> Result<Mesh, String> {
    let Some(peek) = bytes.get(..8) else {
        return Err(format!("scenery.bin 剩余 {} 字节，无法读取批头", bytes.len()));
    };
    let (header, stride, index_bytes) = layout(peek)?;
    let Some((head, rest)) = bytes.split_at_checked(header) else {
        return Err(format!("scenery.bin 剩余 {} 字节，无法读取批头", bytes.len()));
    };
    let len = vertices.checked_mul(stride).and_then(|n| n.checked_add(indices.checked_mul(index_bytes)?));
    let Some((raw, rest)) = len.and_then(|n| rest.split_at_checked(n)) else {
        return Err(format!("scenery.bin 剩余 {} 字节，无法读取 {vertices} 个顶点、{indices} 个索引", rest.len()));
    };
    if !indices.is_multiple_of(3) {
        return Err(format!("scenery.bin 索引数 {indices} 不是 3 的倍数"));
    }
    let (v, i) = raw.split_at(vertices * stride);
    let channel = |at: usize| f32::from_le_bytes(head[at..at + 4].try_into().unwrap());
    let level = |vertex: &[u8], at: usize| u16::from_le_bytes(vertex[at..at + 2].try_into().unwrap()) as f32;
    let mut pos = Vec::with_capacity(vertices);
    let mut uv = Vec::with_capacity(vertices);
    let mut uv2 = Vec::with_capacity(vertices);
    let mut colors = Vec::with_capacity(vertices);
    if stride == V2_STRIDE {
        let minimum = [channel(8), channel(12), channel(16)];
        let scale = [channel(20), channel(24), channel(28)];
        for vertex in v.chunks_exact(stride) {
            let mut floats = vertex[..28].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()));
            let mut float = || floats.next().unwrap();
            pos.push([float(), float(), float()]);
            uv.push([float(), float()]);
            uv2.push([float(), float()]);
            let mut color = [1f32; 3];
            for (index, slot) in color.iter_mut().enumerate() {
                *slot = minimum[index] + level(vertex, 28 + index * 2) * scale[index];
            }
            colors.push([color[0], color[1], color[2], 1.]);
        }
    } else {
        let origin = [channel(8), channel(12), channel(16)];
        let step = channel(20);
        let uv_min = [channel(24), channel(28), channel(32), channel(36)];
        let uv_scale = [channel(40), channel(44), channel(48), channel(52)];
        let minimum = [channel(56), channel(60), channel(64)];
        let scale = [channel(68), channel(72), channel(76)];
        for vertex in v.chunks_exact(stride) {
            pos.push(if stride == STRIDE {
                [origin[0] + level(vertex, 0) * step, origin[1] + level(vertex, 2) * step, origin[2] + level(vertex, 4) * step]
            } else {
                let float = |at: usize| f32::from_le_bytes(vertex[at..at + 4].try_into().unwrap());
                [float(0), float(4), float(8)]
            });
            let at = stride - 14;
            uv.push([uv_min[0] + level(vertex, at) * uv_scale[0], uv_min[1] + level(vertex, at + 2) * uv_scale[1]]);
            uv2.push([uv_min[2] + level(vertex, at + 4) * uv_scale[2], uv_min[3] + level(vertex, at + 6) * uv_scale[3]]);
            let mut color = [1f32; 3];
            for (index, slot) in color.iter_mut().enumerate() {
                *slot = minimum[index] + level(vertex, stride - 6 + index * 2) * scale[index];
            }
            colors.push([color[0], color[1], color[2], 1.]);
        }
    }
    let mut triangles = Vec::with_capacity(indices);
    for face in i.chunks_exact(index_bytes * 3) {
        let mut parts = face.chunks_exact(index_bytes);
        let mut next = || {
            let part = parts.next().unwrap();
            if index_bytes == 2 { u16::from_le_bytes(part.try_into().unwrap()) as u32 } else { u32::from_le_bytes(part.try_into().unwrap()) }
        };
        let [a, b, c] = [next(), next(), next()];
        if a.max(b).max(c) as usize >= vertices {
            return Err(format!("scenery.bin 三角面 {} 索引 [{a},{b},{c}] 超出 {vertices} 个顶点", triangles.len() / 3));
        }
        // 导出时已反转 Z 轴，只需恢复三角形绕序。光照 UV 已换算到整张图集。
        triangles.extend_from_slice(&[a, c, b]);
    }
    // 导出器给材质子网格保留了整件模型的顶点。只去掉索引完全未用的点，
    // 顺序、颜色、两套 UV 和三角面均保持不变。动态门板仍按原顶点编号动画。
    if compact && !triangles.is_empty() {
        let mut remap = vec![u32::MAX; vertices];
        for &id in &triangles {
            remap[id as usize] = 0;
        }
        let mut n = 0;
        for (i, id) in remap.iter_mut().enumerate() {
            if *id == u32::MAX {
                continue;
            }
            *id = n as u32;
            pos[n] = pos[i];
            uv[n] = uv[i];
            uv2[n] = uv2[i];
            colors[n] = colors[i];
            n += 1;
        }
        if n < vertices {
            pos.truncate(n);
            uv.truncate(n);
            uv2.truncate(n);
            colors.truncate(n);
            for id in &mut triangles {
                *id = remap[*id as usize];
            }
        }
    }
    let vertices = pos.len();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, uv2)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(if vertices <= u16::MAX as usize {
            Indices::U16(triangles.iter().map(|&i| i as u16).collect())
        } else {
            Indices::U32(triangles)
        });
    mesh.compute_area_weighted_normals();
    *bytes = rest;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    /// 顶点色与 UV 的量化级数。
    const LEVELS: f32 = 65535.;
    /// 位置网格步长，2^-9 米。
    const STEP: f32 = 1. / 512.;

    /// 按上一版格式写一批：位置和两组 UV 都是 f32，索引 32 位。
    fn v2_batch(vertices: &[[f32; 10]], indices: &[u32]) -> Vec<u8> {
        let color: Vec<[f32; 3]> = vertices.iter().map(|v| [v[7], v[8], v[9]]).collect();
        let minimum = (0..3)
            .map(|c| color.iter().map(|v| v[c]).fold(f32::INFINITY, f32::min))
            .collect::<Vec<_>>();
        let span: Vec<f32> = (0..3)
            .map(|c| color.iter().map(|v| v[c]).fold(f32::NEG_INFINITY, f32::max) - minimum[c])
            .collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(V2_STRIDE as u32).to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        for c in &minimum {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
        for c in &span {
            bytes.extend_from_slice(&(c / LEVELS).to_le_bytes());
        }
        for v in vertices {
            bytes.extend_from_slice(&v[..7].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>());
            for c in 0..3 {
                let level = if span[c] > 0. { ((v[7 + c] - minimum[c]) / span[c] * LEVELS).round() as u16 } else { 0 };
                bytes.extend_from_slice(&level.to_le_bytes());
            }
        }
        for i in indices {
            bytes.extend_from_slice(&i.to_le_bytes());
        }
        bytes
    }

    /// 按当前格式写一批：位置落在网格上，UV 与顶点色按批量化，索引 16 位。
    fn batch(vertices: &[[f32; 10]], indices: &[u32]) -> Vec<u8> {
        let range = |base: usize, count: usize| -> Vec<(f32, f32)> {
            (0..count)
                .map(|c| {
                    let low = vertices.iter().map(|v| v[base + c]).fold(f32::INFINITY, f32::min);
                    let high = vertices.iter().map(|v| v[base + c]).fold(f32::NEG_INFINITY, f32::max);
                    (low, (high - low) / LEVELS)
                })
                .collect()
        };
        let origin: Vec<f32> = (0..3).map(|c| (vertices.iter().map(|v| v[c]).fold(f32::INFINITY, f32::min) / STEP).floor() * STEP).collect();
        let uv = range(3, 4);
        let color = range(7, 3);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(STRIDE as u32).to_le_bytes());
        bytes.extend_from_slice(&INDEX16.to_le_bytes());
        for value in origin.iter().chain(&[STEP]) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        // 与 scenery_bin.py 一致，每组先存所有通道最小值，再存所有步长。
        for channels in [&uv, &color] {
            for (low, _) in channels {
                bytes.extend_from_slice(&low.to_le_bytes());
            }
            for (_, scale) in channels {
                bytes.extend_from_slice(&scale.to_le_bytes());
            }
        }
        assert_eq!(bytes.len(), HEADER);
        for v in vertices {
            for c in 0..3 {
                bytes.extend_from_slice(&(((v[c] - origin[c]) / STEP).round() as u16).to_le_bytes());
            }
            for (offset, (low, scale)) in uv.iter().chain(&color).enumerate() {
                let value = v[3 + offset];
                let level = if *scale > 0. { ((value - low) / scale).round() as u16 } else { 0 };
                bytes.extend_from_slice(&level.to_le_bytes());
            }
        }
        for i in indices {
            bytes.extend_from_slice(&(*i as u16).to_le_bytes());
        }
        bytes
    }

    #[test]
    fn world_space_and_light_uv_survive_batch_boundaries() {
        let mut bytes = batch(
            &[
                [3., 6., -7., 0.25, 0.2, 0.1, 0.625, 0.3, 0.4, 0.5],
                [3., 6., -8., 0.5, 0.2, 0.1, 0.625, 0.31, 0.4, 0.52],
                [4., 6., -7., 0.75, 0.2, 0.1, 0.625, 0.3, 0.42, 0.5],
            ],
            &[0, 1, 2],
        );
        bytes.extend([42, 43, 44]);
        let mut raw = bytes.as_slice();
        let m = mesh(&mut raw, 3, 3).unwrap();
        assert_eq!(raw, [42, 43, 44]);
        assert_eq!(m.indices().unwrap().iter().collect::<Vec<_>>(), [0, 2, 1]);
        let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("缺少位置") };
        assert_eq!(pos[1], [3., 6., -8.]);
        let Some(VertexAttributeValues::Float32x2(uv)) = m.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!("缺少光照 UV") };
        assert_eq!(uv[2], [0.1, 0.625]);
        let Some(VertexAttributeValues::Float32x3(normal)) = m.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!("缺少法线") };
        assert_eq!(normal[0], [0., 1., 0.]);
        // 顶点色按批量化后还原，误差不超过一个量化级。
        let Some(VertexAttributeValues::Float32x4(color)) = m.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!("缺少顶点色") };
        assert!((color[0][0] - 0.3).abs() < 1e-6);
        assert!((color[1][0] - 0.31).abs() < 1e-6);
        assert!((color[2][1] - 0.42).abs() < 1e-6);
        assert!((color[1][2] - 0.52).abs() < 1e-6);
    }

    #[test]
    fn positions_land_on_the_shared_grid() {
        // 相邻两批各自量化，同一世界坐标必须还原成同一个点，接缝才不会裂开。
        let left = batch(&[[1.0004, 2., 3., 0., 0., 0., 0., 1., 1., 1.], [1.0006, 2., 3., 0., 0., 0., 0., 1., 1., 1.]], &[0, 1, 0]);
        let right = batch(&[[1.0005, 2., 3., 0., 0., 0., 0., 1., 1., 1.], [5., 6., 7., 0., 0., 0., 0., 1., 1., 1.]], &[0, 1, 0]);
        let read = |bytes: &[u8]| {
            let mut raw = bytes;
            let m = mesh(&mut raw, 2, 3).unwrap();
            let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("缺少位置") };
            pos.clone()
        };
        let (a, b) = (read(&left), read(&right));
        assert_eq!(a[0], b[0]);
        // 误差不超过半个网格步长。
        assert!((a[0][0] - 1.0004).abs() <= STEP / 2.);
        assert!((a[1][0] - 1.0006).abs() <= STEP / 2.);
    }

    #[test]
    fn constant_color_channel_survives_quantization() {
        let bytes = batch(&[[1., 2., 3., 0., 0., 0., 0., 1., 1., 1.]], &[0, 0, 0]);
        let mut raw = bytes.as_slice();
        let m = mesh(&mut raw, 1, 3).unwrap();
        let Some(VertexAttributeValues::Float32x4(color)) = m.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!("缺少顶点色") };
        assert_eq!(color[0], [1., 1., 1., 1.]);
    }

    #[test]
    fn previous_format_still_reads_exactly() {
        let mut bytes = v2_batch(&[[3.25, 6.5, -7.125, 0.25, 0.2, 0.1, 0.625, 0.3, 0.4, 0.5]], &[0, 0, 0]);
        bytes.extend([7, 8]);
        let mut raw = bytes.as_slice();
        let m = mesh(&mut raw, 1, 3).unwrap();
        assert_eq!(raw, [7, 8]);
        let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("缺少位置") };
        assert_eq!(pos[0], [3.25, 6.5, -7.125]);
        let Some(VertexAttributeValues::Float32x2(uv)) = m.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!("缺少光照 UV") };
        assert_eq!(uv[0], [0.1, 0.625]);
    }

    #[test]
    fn wide_batches_keep_float_positions() {
        // 跨度超过 65535 个网格步长时保留 f32 位置，步长写在批头里。
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(STRIDE_FLOAT as u32).to_le_bytes());
        bytes.extend_from_slice(&INDEX16.to_le_bytes());
        for value in [0f32, 0., 0., STEP] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for _ in 0..4 {
            bytes.extend_from_slice(&0f32.to_le_bytes());
            bytes.extend_from_slice(&0f32.to_le_bytes());
        }
        for _ in 0..3 {
            bytes.extend_from_slice(&0f32.to_le_bytes());
            bytes.extend_from_slice(&0f32.to_le_bytes());
        }
        assert_eq!(bytes.len(), HEADER);
        for value in [0.5f32, 1.5, -2.5] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for _ in 0..7 {
            bytes.extend_from_slice(&0u16.to_le_bytes());
        }
        bytes.extend_from_slice(&[0u8, 0, 0, 0, 0, 0]);
        let mut raw = bytes.as_slice();
        let m = mesh(&mut raw, 1, 3).unwrap();
        let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("缺少位置") };
        assert_eq!(pos[0], [0.5, 1.5, -2.5]);
        assert!(raw.is_empty());
    }

    #[test]
    fn compact_static_mesh_preserves_indexed_attributes() {
        let mut vertices = [[0.; 10]; 5];
        vertices[0][0] = 900.;
        vertices[2][2] = -900.;
        vertices[1][0] = 1.;
        vertices[4][1] = 1.;
        vertices[3][4] = 0.73;
        vertices[1][5] = 0.34;
        vertices[4][7] = 0.92;
        let bytes = v2_batch(&vertices, &[4, 1, 3]);
        let source = mesh(&mut bytes.as_slice(), 5, 3).unwrap();
        let tight = decode(&mut bytes.as_slice(), 5, 3, true).unwrap();
        assert_eq!(source.count_vertices(), 5);
        assert_eq!(tight.count_vertices(), 3);
        for (a, b) in source.indices().unwrap().iter().zip(tight.indices().unwrap().iter()) {
            for key in [Mesh::ATTRIBUTE_POSITION, Mesh::ATTRIBUTE_NORMAL, Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1, Mesh::ATTRIBUTE_COLOR] {
                let size = key.format.size() as usize;
                assert_eq!(&source.attribute(key).unwrap().get_bytes()[a * size..(a + 1) * size], &tight.attribute(key).unwrap().get_bytes()[b * size..(b + 1) * size]);
            }
        }
    }

    #[test]
    fn invalid_input_keeps_current_batch() {
        // 批头必须合法，才能实际走到索引越界检查。
        let bytes = batch(&[[0.; 10]; 3], &[3, 1, 2]);
        for (v, i) in [(3, 3), (3, 2), (3, 6), (usize::MAX, 3), (3, usize::MAX)] {
            let mut raw = bytes.as_slice();
            assert!(mesh(&mut raw, v, i).is_err());
            assert_eq!(raw.len(), bytes.len());
        }
    }
}
