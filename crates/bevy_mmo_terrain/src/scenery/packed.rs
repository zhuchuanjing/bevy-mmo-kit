//! 仅用于内存驻留。按原始顶点顺序删掉未引用顶点，逐列选择常量、4 位、8 位或原始字。
//! 位置、UV 及烘焙光照均按位还原，不改变文件格式和相邻地块的接缝。
use super::{Mesh, decode, layout};

pub(crate) struct Packed {
    vertices: usize,
    indices: usize,
    bytes: Box<[u8]>,
}

pub(crate) struct Encoder {
    table: Vec<u16>,
    palette: Vec<u16>,
    ids: Vec<u8>,
}

impl Default for Encoder {
    fn default() -> Self {
        Self { table: vec![u16::MAX; 65536], palette: Vec::new(), ids: Vec::new() }
    }
}

fn word(b: &[u8]) -> usize {
    u16::from_le_bytes([b[0], b[1]]) as usize
}

impl Encoder {
    // 只处理已经由 decode 校验过的批次。
    pub(crate) fn pack(&mut self, raw: &[u8], vertices: usize, indices: usize) -> Packed {
        let (header, stride, width) = layout(raw).unwrap();
        let (data, faces) = raw[header..].split_at(vertices * stride);
        let index = |b: &[u8]| if width == 2 { word(b) } else { u32::from_le_bytes(b.try_into().unwrap()) as usize };
        let mut remap = vec![u32::MAX; vertices];
        for face in faces.chunks_exact(width) {
            remap[index(face)] = 0;
        }
        let mut rows = Vec::with_capacity(vertices.min(indices));
        for (i, slot) in remap.iter_mut().enumerate() {
            if *slot == 0 || indices == 0 {
                *slot = rows.len() as u32;
                rows.push(i * stride);
            }
        }
        let mut bytes = raw[..header].to_vec();
        for offset in (0..stride).step_by(2) {
            let values = rows.iter().map(|&row| word(&data[row + offset..]));
            self.ids.clear();
            for value in values.clone() {
                let id = &mut self.table[value];
                if *id == u16::MAX {
                    if self.palette.len() == 256 { break; }
                    *id = self.palette.len() as u16;
                    self.palette.push(value as u16);
                }
                self.ids.push(*id as u8);
            }
            let count = self.palette.len();
            let size = match count { 1 => 0, 2..=16 => rows.len().div_ceil(2), _ => rows.len() };
            if self.ids.len() != rows.len() || 2 * count + size >= rows.len() * 2 {
                bytes.extend(0u16.to_le_bytes());
                for value in values { bytes.extend((value as u16).to_le_bytes()); }
            } else {
                bytes.extend((count as u16).to_le_bytes());
                for &v in &self.palette { bytes.extend(v.to_le_bytes()); }
                if count > 16 {
                    bytes.extend_from_slice(&self.ids);
                } else if count > 1 {
                    bytes.extend(self.ids.chunks(2).map(|pair| pair[0] | (pair.get(1).copied().unwrap_or(0) << 4)));
                }
            }
            for v in self.palette.drain(..) { self.table[v as usize] = u16::MAX; }
        }
        for face in faces.chunks_exact(width) {
            bytes.extend_from_slice(&remap[index(face)].to_le_bytes()[..width]);
        }
        Packed { vertices: rows.len(), indices, bytes: bytes.into_boxed_slice() }
    }
}

impl Packed {
    pub(crate) fn mesh(&self) -> Mesh {
        let (header, stride, width) = layout(&self.bytes).unwrap();
        let mut raw = Vec::with_capacity(header + self.vertices * stride + self.indices * width);
        raw.extend_from_slice(&self.bytes[..header]);
        raw.resize(header + self.vertices * stride, 0);
        let mut input = &self.bytes[header..];
        for offset in (0..stride).step_by(2) {
            let count = word(input);
            let (palette, ids) = input[2..].split_at(count * 2);
            for (i, row) in raw[header..].chunks_exact_mut(stride).enumerate() {
                let value = match count {
                    0 => &ids[i * 2..],
                    1 => palette,
                    2..=16 => &palette[2 * ((ids[i / 2] >> ((i % 2) * 4)) & 15) as usize..],
                    _ => &palette[2 * ids[i] as usize..],
                };
                row[offset..offset + 2].copy_from_slice(&value[..2]);
            }
            let size = match count {
                0 => self.vertices * 2,
                1 => 0,
                2..=16 => self.vertices.div_ceil(2),
                _ => self.vertices,
            };
            input = &ids[size..];
        }
        raw.extend_from_slice(input);
        decode(&mut raw.as_slice(), self.vertices, self.indices, false).expect("已校验地物重建失败")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenery::{HEADER, STRIDE};

    fn check(mesh: &Mesh, restored: &Mesh) {
        assert_eq!(mesh.indices(), restored.indices());
        for (attr, values) in mesh.attributes() {
            assert_eq!(values.get_bytes(), restored.attribute(attr.id).unwrap().get_bytes(), "地物重建后属性 {} 不符", attr.name);
        }
    }

    #[test]
    fn packed_columns_restore_odd_counts_unused_vertices_and_full_words() {
        let mut encoder = Encoder::default();
        for n in [3usize, 33, 603, 513] {
            let mut raw = vec![0; HEADER];
            raw[..4].copy_from_slice(&(STRIDE as u32).to_le_bytes());
            raw[4..8].copy_from_slice(&2_u32.to_le_bytes());
            for offset in [20, 40, 44, 48, 52, 68, 72, 76] {
                raw[offset..offset + 4].copy_from_slice(&0.001_f32.to_le_bytes());
            }
            for i in 0..=n as u16 {
                for x in [i, i % 7, i % 11, i % 16, i % 256, i % 53, 65535, 0, 12, i % 257] {
                    raw.extend(x.to_le_bytes());
                }
            }
            for i in (1..=n as u16).rev() { raw.extend(i.to_le_bytes()); }
            let packed = encoder.pack(&raw, n + 1, n);
            assert_eq!(packed.vertices, n);
            let original = decode(&mut raw.as_slice(), n + 1, n, true).unwrap();
            check(&original, &packed.mesh());
            check(&original, &packed.mesh());
        }
    }

    #[test]
    #[ignore = "用本机已转换场景逐批核对静态地物"]
    fn packed_real_scene() {
        let base = std::path::PathBuf::from(std::env::var_os("MMO_SCENE_TEST").unwrap());
        let map: serde_json::Value = serde_json::from_slice(&std::fs::read(base.join("map.json")).unwrap()).unwrap();
        let data = std::fs::read(base.join("scenery.bin")).unwrap();
        let mut bytes = data.as_slice();
        let mut encoder = Encoder::default();
        let (mut count, mut original, mut packed, mut colors) = (0usize, 0usize, 0usize, 0usize);
        for batch in map["batches"].as_array().unwrap() {
            let before = bytes;
            let v = batch["vertices"].as_u64().unwrap() as usize;
            let i = batch["indices"].as_u64().unwrap() as usize;
            let mesh = decode(&mut bytes, v, i, true).unwrap();
            if !matches!(batch["mode"].as_str(), Some("mask" | "opaque")) || !batch["gate"].is_null() || !batch["moving_gate"].is_null() { continue; }
            let raw = &before[..before.len()-bytes.len()];
            let block = encoder.pack(raw, v, i);
            check(&mesh, &block.mesh());
            if let Some(bevy::mesh::VertexAttributeValues::Float32x4(values)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
                && values.iter().flatten().all(|x| (0.0..=1.0).contains(x)) { colors += values.len(); }
            count += 1;
            original += raw.len();
            packed += block.bytes.len();
        }
        assert!(bytes.is_empty());
        assert!(count > 0 && packed < original);
        println!("逐批还原成功 {count} 批，地物字节 {original} → {packed}，合批前可用 8 位颜色的顶点 {colors}");
    }
}
