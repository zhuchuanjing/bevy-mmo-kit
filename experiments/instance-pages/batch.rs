//! 在空间剔除和 LOD 选择之后组批。调用者把材质、照明、通道、LOD 和栅格状态一起作为键。
//! 水、半透明、蒙皮和独立机关不进入该接口。网格顶点已经是世界坐标。
use bevy::{mesh::VertexAttributeValues as Values, prelude::*};
use std::{collections::HashMap, hash::Hash};

#[derive(Hash, Eq, PartialEq)]
pub struct Topology<K> {
    pub state: K,
    pub vertices: u32,
    pub indices: Vec<u32>,
}

pub struct Rows {
    pub objects: Vec<u32>,
    pub words: Vec<u32>,
}

pub type Batches<K> = HashMap<Topology<K>, Rows>;

/// 相同三角面共享索引。每行保留位置、材质 UV、光照 UV、颜色和面积加权法线的原始位。
pub fn add<K: Eq + Hash>(
    groups: &mut Batches<K>,
    state: K,
    object: u32,
    mesh: &Mesh,
) -> Result<(), String> {
    let (
        Some(Values::Float32x3(p)),
        Some(Values::Float32x2(uv)),
        Some(Values::Float32x2(light)),
        Some(Values::Float32x4(rgb)),
        Some(Values::Float32x3(normal)),
        Some(faces),
    ) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_UV_0),
        mesh.attribute(Mesh::ATTRIBUTE_UV_1),
        mesh.attribute(Mesh::ATTRIBUTE_COLOR),
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.indices(),
    )
    else {
        return Err(format!("实例 {object} 的静态地物布局不符"));
    };
    if p.is_empty()
        || [uv.len(), light.len(), rgb.len(), normal.len()]
            .iter()
            .any(|&n| n != p.len())
        || rgb.iter().any(|v| v[3] != 1.)
        || faces.is_empty()
        || faces.len() % 3 != 0
        || faces.iter().any(|i| i >= p.len())
        || p.len() > u32::MAX as usize
    {
        return Err(format!("实例 {object} 顶点、颜色或索引无效"));
    }
    let key = Topology {
        state,
        vertices: p.len() as u32,
        indices: faces.iter().map(|i| i as u32).collect(),
    };
    let row = groups.entry(key).or_insert_with(|| Rows {
        objects: Vec::new(),
        words: Vec::new(),
    });
    row.objects.push(object);
    row.words.reserve(p.len() * 13);
    for i in 0..p.len() {
        row.words.extend(p[i].map(f32::to_bits));
        row.words.extend(uv[i].map(f32::to_bits));
        row.words.extend(light[i].map(f32::to_bits));
        row.words.extend(rgb[i][..3].iter().map(|x| x.to_bits()));
        row.words.extend(normal[i].map(f32::to_bits));
    }
    Ok(())
}
