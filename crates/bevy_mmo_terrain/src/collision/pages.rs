//! 静态碰撞页。四米桶使用 Bevy XZ，六十四米页使用地图的正向 XY。
use super::{Bucket, Models, WALL, support_index, wall_buckets};
use bevy::prelude::{IVec2, Vec2};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, io};

pub(super) const WALL_INDEX: &[u8; 8] = b"\xff\xff\xff\xffCPX1";
pub(crate) const SUPPORT_INDEX: &[u8; 8] = b"\xff\xff\xff\xffCSX1";
const BODY: &[u8; 8] = b"\xff\xff\xff\xffCPB1";
const SIDE: f32 = 64.;

struct Entry {
    name: String,
    size: usize,
    digest: [u8; 32],
}

/// 只跟踪已装入的桶号。动态机关的支撑格仍独立存放在 Models::decks。
struct Loaded {
    walls: Vec<IVec2>,
    support: Vec<IVec2>,
}

pub(super) struct Index {
    grid: [usize; 2],
    last: IVec2,
    removed: [u8; 32],
    entries: HashMap<IVec2, Entry>,
    loaded: HashMap<IVec2, Loaded>,
}

fn coord(row: &[u8]) -> IVec2 {
    IVec2::new(
        u16::from_le_bytes([row[0], row[1]]) as i32,
        u16::from_le_bytes([row[2], row[3]]) as i32,
    )
}

fn word(row: &[u8]) -> usize {
    u32::from_le_bytes(row[..4].try_into().unwrap()) as usize
}

fn distance_squared(id: IVec2, center: Vec2) -> f32 {
    let min = id.as_vec2() * SIDE;
    center.distance_squared(center.clamp(min, min + Vec2::splat(SIDE)))
}

impl Index {
    pub(super) fn read(raw: &[u8], support: &[u8], grid: [usize; 2]) -> io::Result<Self> {
        let bad = || {
            io::Error::other(format!(
                "walls.bin 与 surfaces.bin 碰撞页目录无效，尺寸 {grid:?}，长度 {} 和 {}",
                raw.len(),
                support.len()
            ))
        };
        if !raw.starts_with(WALL_INDEX)
            || raw.len() < 48
            || !support.starts_with(SUPPORT_INDEX)
            || support.len() != 72
            || support[40..] != Sha256::digest(raw)[..]
            || grid.iter().any(|n| !(1..=8192).contains(n))
            || coord(&raw[8..]).to_array() != grid.map(|n| n as i32)
        {
            return Err(bad());
        }
        let last = IVec2::from_array(grid.map(|n| ((n - 1) / 128) as i32));
        let count = word(&raw[12..]);
        if count > ((last.x + 1) * (last.y + 1)) as usize || raw.len() != 48 + 40 * count {
            return Err(bad());
        }
        let mut entries = HashMap::with_capacity(count);
        for row in raw[48..].chunks_exact(40) {
            let id = coord(row);
            let digest: [u8; 32] = row[8..].try_into().unwrap();
            let size = word(&row[4..]);
            let name = format!("{:x}.bin", sha2::digest::Output::<Sha256>::from(digest));
            if id.cmpgt(last).any()
                || size < 88
                || entries.insert(id, Entry { name, size, digest }).is_some()
            {
                return Err(bad());
            }
        }
        Ok(Self {
            grid,
            last,
            removed: raw[16..48].try_into().unwrap(),
            entries,
            loaded: HashMap::new(),
        })
    }

    fn page(&self, bucket: IVec2) -> IVec2 {
        IVec2::new(bucket.x >> 4, (-1 - bucket.y).max(0) >> 4).min(self.last)
    }

    pub(super) fn bucket_ready(&self, bucket: IVec2) -> bool {
        if bucket.x < 0
            || bucket.y > 0
            || bucket.x > (self.grid[0] / 8) as i32
            || bucket.y < -(self.grid[1].div_ceil(8) as i32)
        {
            return true;
        }
        let key = self.page(bucket);
        self.loaded.contains_key(&key) || !self.entries.contains_key(&key)
    }
}

fn attach(target: &mut HashMap<IVec2, Bucket>, key: IVec2, mut faces: Bucket) {
    if let Some(layer) = target.remove(&key) {
        // 先装入的机关也要排在静态面后方，保留同距离命中和逆序移除行为。
        let mut merged = faces.expanded().into_owned();
        let tail = layer.expanded();
        debug_assert_eq!(tail.len(), layer.dynamic);
        merged.extend_from_slice(&tail);
        faces = Bucket::ready(merged);
        faces.dynamic = tail.len();
        faces.pack();
    }
    target.insert(key, faces);
}

fn detach(target: &mut HashMap<IVec2, Bucket>, key: IVec2) {
    if let Some(faces) = target.remove(&key)
        && faces.dynamic > 0
    {
        let mut merged = faces.expanded().into_owned();
        let mut layer = Bucket::ready(merged.split_off(merged.len() - faces.dynamic));
        layer.dynamic = faces.dynamic;
        layer.pack();
        target.insert(key, layer);
    }
}

impl Models {
    pub fn is_paged(&self) -> bool {
        self.directory.is_some()
    }

    /// 无记录的空区不需要下载。恰在页边缘时，射线桶与半米支撑格可能分属两页。
    pub fn ready_at(&self, p: Vec2) -> bool {
        let Some(index) = &self.directory else {
            return true;
        };
        if !p.is_finite()
            || p.min_element() < 0.
            || p.x > index.grid[0] as f32 * 0.5
            || p.y > index.grid[1] as f32 * 0.5
        {
            return false;
        }
        let bucket = Self::cell(Vec2::new(p.x, -p.y));
        let (support, _) = support_index::locate((p * 2.).floor().as_ivec2());
        index.bucket_ready(bucket) && (bucket == support || index.bucket_ready(support))
    }

    /// 返回按距查询点从近到远排序的缺页。调用方合并在途请求，按当前地图验证回包。
    pub fn pending_pages(&self, center: Vec2, radius: f32) -> Vec<String> {
        let Some(index) = &self.directory else {
            return vec![];
        };
        if !center.is_finite() || radius.is_nan() || radius < 0. {
            return vec![];
        }
        let low = (((center - Vec2::splat(radius)) / SIDE)
            .ceil()
            .max(Vec2::ONE)
            .as_ivec2()
            - IVec2::ONE)
            .min(index.last);
        let high = ((center + Vec2::splat(radius)) / SIDE)
            .floor()
            .as_ivec2()
            .min(index.last);
        let mut out = Vec::new();
        for x in low.x..=high.x {
            for y in low.y..=high.y {
                let id = IVec2::new(x, y);
                if index.loaded.contains_key(&id) {
                    continue;
                }
                let Some(entry) = index.entries.get(&id) else {
                    continue;
                };
                let distance = distance_squared(id, center);
                if distance <= radius * radius {
                    out.push((distance, &entry.name));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.into_iter().map(|(_, name)| name.clone()).collect()
    }

    /// 完成摘要、桶归属、机关重叠和索引校验后才一次性挂入页面。重复回包不叠加。
    pub fn install_page(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let bad = || {
            io::Error::other(format!(
                "碰撞页 {name} 长度 {}、归属、索引或内容错误",
                bytes.len()
            ))
        };
        let index = self.directory.as_mut().ok_or_else(bad)?;
        if bytes.len() < 88 || !bytes.starts_with(BODY) {
            return Err(bad());
        }
        let id = coord(&bytes[8..]);
        let entry = index.entries.get(&id).ok_or_else(bad)?;
        if entry.name != name
            || entry.size != bytes.len()
            || Sha256::digest(bytes)[..] != entry.digest
        {
            return Err(bad());
        }
        if index.loaded.contains_key(&id) {
            return Ok(());
        }
        let (wall, rest) = bytes[20..]
            .split_at_checked(word(&bytes[12..]))
            .ok_or_else(bad)?;
        let (support, index_data) = rest.split_at_checked(word(&bytes[16..])).ok_or_else(bad)?;
        if !wall.starts_with(WALL) || wall.get(16..48) != Some(&index.removed[..]) {
            return Err(bad());
        }
        let [w, h] = index.grid;
        let walls = wall_buckets(wall, w, h)?;
        let tiles = support_index::indexed_tiles(support, index_data, index.grid)?;
        if (walls.is_empty() && tiles.is_empty())
            || walls
                .keys()
                .chain(tiles.keys())
                .any(|&key| index.page(key) != id)
        {
            return Err(bad());
        }
        for &cell in self.decks.keys() {
            let (key, slot) = support_index::locate(cell);
            if tiles
                .get(&key)
                .is_some_and(|tile| tile.height(slot).is_some())
            {
                return Err(io::Error::other(format!(
                    "碰撞页 {name} 重叠的机关支撑格 {cell}"
                )));
            }
        }
        let loaded = Loaded {
            walls: walls.keys().copied().collect(),
            support: tiles.keys().copied().collect(),
        };
        for (key, bucket) in walls {
            attach(&mut self.walls, key, bucket);
        }
        for (key, tile) in tiles {
            attach(
                &mut self.triangles,
                key,
                Bucket {
                    support: Some(tile.clone()),
                    ..Default::default()
                },
            );
            self.pages.insert(key, tile);
        }
        index.loaded.insert(id, loaded);
        Ok(())
    }

    /// 仅扫描当前驻留页。保留机关运动状态，玩家再次靠近时按原顺序重新合并。
    pub fn retain_pages(&mut self, center: Vec2, radius: f32) {
        let Some(index) = self.directory.as_mut() else {
            return;
        };
        if !center.is_finite() || radius.is_nan() || radius < 0. {
            return;
        }
        index.loaded.retain(|&id, loaded| {
            if distance_squared(id, center) <= radius * radius {
                return true;
            }
            for &cell in &loaded.walls {
                detach(&mut self.walls, cell);
            }
            for &cell in &loaded.support {
                detach(&mut self.triangles, cell);
                self.pages.remove(&cell);
            }
            false
        });
    }
}

#[cfg(test)]
mod tests;
