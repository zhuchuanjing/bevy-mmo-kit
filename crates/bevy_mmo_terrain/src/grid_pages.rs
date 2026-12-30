//! 玩家路线只需低四位，远程寻路仍能遍历完整地图。已加载页还原全部有向边。
//! 机关涉及的 8×8 个半米格为私有可写区，换页不会覆盖机关状态。
use crate::grid::GridFlags;
use crate::scenery::pages::Page;
use bevy::prelude::Vec2;
use std::{io, sync::Arc};
const SIDE: usize = 128;
const FULL: usize = 1 << 31;
pub(crate) const MAGIC: &[u8; 8] = b"\xff\xff\xff\xffBGP1";

struct Cell {
    page: Option<Page>,
    data: Option<Arc<[u8]>>,
    center: Vec2,
}
pub(crate) struct Routes {
    pages: Vec<Cell>,
    cols: usize,
    tiles: usize,
    start: usize,
    body: usize,
}

fn offset(raw: &[u8], pos: usize) -> usize {
    u32::from_le_bytes(raw[pos..pos + 4].try_into().unwrap()) as usize
}

impl Routes {
    pub(crate) fn parse(raw: &[u8], map: i32, w: usize, h: usize) -> io::Result<Self> {
        let bad = || {
            io::Error::other(format!(
                "地图 {map} 的 BGP1 阻挡索引与 {w}×{h} 不符，长度 {}",
                raw.len()
            ))
        };
        if !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || raw.len() < 16
            || raw[8..12] != map.to_le_bytes()
            || raw[12..14] != (w as u16).to_le_bytes()
            || raw[14..16] != (h as u16).to_le_bytes()
        {
            return Err(bad());
        }
        let (rows, cols) = (w.div_ceil(64), h.div_ceil(64));
        let tiles = h.div_ceil(4);
        let start = 16 + rows * cols * 32;
        let body = start + w.div_ceil(4) * tiles * 4;
        if raw.len() < body {
            return Err(bad());
        }
        let pages = raw[16..start]
            .chunks_exact(32)
            .enumerate()
            .map(|(i, hash)| {
                let page = hash[1..].iter().any(|&b| b != 0).then(|| Page {
                    digest: hash.try_into().unwrap(),
                    len: SIDE * SIDE,
                });
                let center =
                    Vec2::new((i / cols) as f32, (i % cols) as f32) * 64. + Vec2::splat(32.);
                Cell {
                    page,
                    data: None,
                    center,
                }
            })
            .collect();
        let mut end = 0;
        let mut writable = std::collections::HashSet::new();
        for pos in (start..body).step_by(4) {
            let code = offset(raw, pos);
            if code < 16 {
                continue;
            }
            if code & FULL != 0 {
                if code - FULL != end {
                    return Err(bad());
                }
                writable.insert(end);
                writable.insert(end + 32);
                end += 64;
            } else {
                let idx = code - 16;
                if idx > end || !idx.is_multiple_of(32) || writable.contains(&idx) {
                    return Err(bad());
                }
                if idx == end {
                    end += 32;
                }
            }
        }
        if end != raw.len() - body {
            return Err(bad());
        }
        Ok(Self {
            pages,
            cols,
            tiles,
            start,
            body,
        })
    }

    #[inline]
    fn tile(&self, raw: &[u8], x: usize, z: usize) -> (usize, usize) {
        let i = x / 8 * self.tiles + z / 8;
        (offset(raw, self.start + 4 * i), x % 8 * 8 + z % 8)
    }

    pub(crate) fn gate(&self, raw: &[u8], x: usize, z: usize) -> Option<usize> {
        let (code, j) = self.tile(raw, x, z);
        (code & FULL != 0).then(|| self.body + (code - FULL) + j)
    }
    #[inline]
    pub(crate) fn ready(&self, p: Vec2) -> bool {
        let id = (p.x as usize / 64) * self.cols + p.y as usize / 64;
        self.pages
            .get(id)
            .is_some_and(|c| c.page.is_none() || c.data.is_some())
    }
    pub(crate) fn pending(&self, p: Vec2, r: f32) -> Vec<String> {
        let mut near = Vec::new();
        for cell in &self.pages {
            let Some(page) = cell.page else { continue };
            if cell.data.is_some() {
                continue;
            }
            let d = distance_sq(cell.center, p);
            if d <= r * r {
                near.push((d, page));
            }
        }
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().map(|(_, page)| page.file()).collect()
    }
    pub(crate) fn retain(&mut self, p: Vec2, r: f32) {
        for cell in &mut self.pages {
            if distance_sq(cell.center, p) > r * r {
                cell.data = None;
            }
        }
    }
    pub(crate) fn install(
        &mut self,
        raw: &[u8],
        stride: usize,
        name: &str,
        data: &[u8],
    ) -> io::Result<bool> {
        if data.len() != SIDE * SIDE {
            return Ok(false);
        }
        // 同一加载队列也包含模型碰撞页。摘要计算一次，避免为全图每页反复格式化文件名。
        use sha2::{Digest, Sha256};
        let page = Page {
            digest: Sha256::digest(data).into(),
            len: data.len(),
        };
        if !self.pages.iter().any(|cell| cell.page == Some(page)) {
            return Ok(false);
        }
        if page.file() != name {
            return Err(io::Error::other(format!("阻挡页 {name} 摘要不匹配")));
        }
        let data: Arc<[u8]> = data.into();
        for i in 0..self.pages.len() {
            if self.pages[i].page != Some(page) {
                continue;
            }
            let (x, z) = (i / self.cols * SIDE, i % self.cols * SIDE);
            for u in 0..SIDE {
                if (x + u) / 8 >= (self.body - self.start) / 4 / self.tiles {
                    break;
                }
                for v in 0..SIDE.min(stride - z) {
                    if self.gate(raw, x + u, z + v).is_none()
                        && self.flag(raw, x + u, z + v, false) != data[u * SIDE + v] & 15
                    {
                        return Err(io::Error::other(format!(
                            "阻挡页 {name} 与寻路索引不符，格 {},{}",
                            x + u,
                            z + v
                        )));
                    }
                }
            }
            self.pages[i].data = Some(data.clone());
        }
        Ok(true)
    }
}
fn distance_sq(center: Vec2, p: Vec2) -> f32 {
    ((p - center).abs() - Vec2::splat(32.))
        .max(Vec2::ZERO)
        .length_squared()
}

#[cfg(test)]
mod tests {
    use crate::collision::Blocking;
    use bevy::prelude::*;
    use sha2::{Digest, Sha256};

    fn grid() -> (Vec<u8>, String, Vec<u8>) {
        let mut raw = super::MAGIC.to_vec();
        raw.extend_from_slice(&5_i32.to_le_bytes());
        raw.extend_from_slice(&8_u16.to_le_bytes());
        raw.extend_from_slice(&4_u16.to_le_bytes());
        let mut page = vec![0; 128 * 128];
        for row in 0..16 {
            page[row * 128..row * 128 + 8].fill(255);
        }
        let digest = Sha256::digest(&page);
        raw.extend_from_slice(&digest);
        raw.extend_from_slice(&(super::FULL as u32).to_le_bytes());
        raw.extend_from_slice(&80_u32.to_le_bytes());
        raw.extend_from_slice(&[255; 64]);
        raw.extend_from_slice(&[255; 32]);
        (raw, format!("{digest:x}.bin"), page)
    }

    #[test]
    fn page_eviction_preserves_gate_and_global_path() {
        let (raw, name, page) = grid();
        let mut b = Blocking::from_bytes("方向", raw, 5, 8, 4, false).unwrap();
        let (a, c) = ([2., 2.], [6., 2.]);
        assert!(b.grid().clear(a, c));
        assert!(!b.npc_grid().clear(a, c));
        assert!(!b.ready_at(c.into()));
        assert!(b.install_page(&name, &page).unwrap());
        assert!(b.npc_grid().clear(a, c));
        let pos = b.gate_offset(2 * 8 + 4).unwrap();
        b.raw[pos] = 0;
        b.retain_pages(Vec2::splat(200.), 16.);
        assert!(!b.ready_at(c.into()));
        assert_eq!(b.pending_pages(Vec2::ZERO, 16.), [name.clone()]);
        assert!(b.install_page(&name, &page).unwrap());
        assert!(!b.grid().clear([1., 2.], c));
        assert!(!b.npc_grid().clear([1., 2.], c));
    }

    #[test]
    fn index_rejects_writable_alias_and_short_palette() {
        let (mut raw, _, _) = grid();
        for len in 8..raw.len() {
            assert!(Blocking::from_bytes("索引", raw[..len].to_vec(), 5, 8, 4, false).is_err());
        }
        raw[52..56].copy_from_slice(&16u32.to_le_bytes());
        raw.truncate(raw.len() - 32);
        assert!(Blocking::from_bytes("索引", raw, 5, 8, 4, false).is_err());
    }
}

impl GridFlags for Routes {
    fn flag(&self, raw: &[u8], x: usize, z: usize, mesh: bool) -> u8 {
        let (code, j) = self.tile(raw, x, z);
        if code & FULL != 0 {
            return raw[self.body + (code - FULL) + j];
        }
        if mesh {
            let id = x / SIDE * self.cols + z / SIDE;
            let page = &self.pages[id];
            if page.page.is_none() {
                return raw[16 + 32 * id];
            }
            return page
                .data
                .as_ref()
                .map_or(0, |data| data[x % SIDE * SIDE + z % SIDE]);
        }
        if code < 16 {
            return code as u8;
        }
        (raw[self.body + (code - 16) + j / 2] >> (4 * (j % 2))) & 15
    }
}
