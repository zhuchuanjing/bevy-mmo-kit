//! 测试程序从实际运行包生成实例回读输入。只接受静态地物，保留真实解码与面积加权法线。
mod batch;
use bevy::{mesh::VertexAttributeValues as Values, prelude::*};
use bevy_mmo_terrain::scenery::pages::{Pages, Reader};
use std::{
    fs,
    io::{BufWriter, Write},
    path::PathBuf,
};
fn main() {
    let [meta, core, cells, out, x, z, distance]: [String; 7] = std::env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .expect("批次表 主包 块目录 输出 x z 半径");
    let center = Vec2::new(x.parse().unwrap(), z.parse().unwrap());
    let radius: f32 = distance.parse().unwrap();
    let bytes = fs::read(core).unwrap();
    let meta = fs::read_to_string(meta).unwrap();
    let mut stream = Reader::new(&bytes, meta.lines().count()).unwrap();
    let mut groups = batch::Batches::new();
    let mut cache = Pages::new();
    for (i, line) in meta.lines().enumerate() {
        let [n, m, key]: [usize; 3] = line
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let (geometry, item) = stream.read(n, m, key != 0, false).unwrap();
        let Some(item) = item else { continue };
        let Some(Values::Float32x3(p)) = geometry.attribute(Mesh::ATTRIBUTE_POSITION) else {
            unreachable!()
        };
        let mut lo = Vec2::splat(f32::INFINITY);
        let mut hi = -lo;
        for v in p {
            let point = Vec2::new(v[0], v[2]);
            lo = lo.min(point);
            hi = hi.max(point);
        }
        if ((lo + hi) * 0.5).distance(center) >= radius {
            continue;
        }
        cache.entry(item.page()).or_insert_with_key(|page| {
            let data = fs::read(PathBuf::from(&cells).join(page.file())).unwrap();
            page.validate(&data).unwrap();
            data
        });
        batch::add(&mut groups, key, i as u32, &item.mesh(&cache)).unwrap();
    }
    stream.finish().unwrap();
    let mut file = BufWriter::new(fs::File::create(out).unwrap());
    let mut rows: Vec<_> = groups
        .into_iter()
        .filter(|(_, r)| r.objects.len() > 1)
        .collect();
    rows.sort_by_key(|(_, r)| r.objects[0]);
    for (key, row) in rows {
        for i in [
            key.vertices,
            row.objects.len() as u32,
            key.indices.len() as u32,
        ]
        .into_iter()
        .chain(key.indices)
        .chain(row.words)
        {
            file.write_all(&i.to_le_bytes()).unwrap();
        }
    }
    file.flush().unwrap();
}
