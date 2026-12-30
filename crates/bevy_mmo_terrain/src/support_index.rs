//! 静态支撑面。三角形原样保存，同一三角形覆盖的连续格共用段头。
//! 段长为零表示单个精确格，机关移除仍按 44 字节原记录逐字节匹配。
use bevy::prelude::IVec2;
use std::{collections::HashMap, io, sync::Arc};

const MAGIC: &[u8; 8] = b"\xff\xff\xff\xffSRF1";
const HEADER: usize = 20;

fn word(b: &[u8]) -> usize {
    u32::from_le_bytes(b[..4].try_into().unwrap()) as usize
}

fn invalid() -> io::Error {
    io::Error::other("surfaces.bin 支撑面版本、长度、高度字典或索引错误")
}

struct Layout {
    start: usize,
    count: usize,
    palette: usize,
}

fn layout(data: &[u8]) -> io::Result<Option<Layout>> {
    if !data.starts_with(&MAGIC[..4]) {
        return if data.len() % 44 == 0 {
            Ok(None)
        } else {
            Err(invalid())
        };
    }
    if data.len() < HEADER || !data.starts_with(MAGIC) {
        return Err(invalid());
    }
    let count = word(&data[8..]);
    let unique = word(&data[12..]);
    let heights = word(&data[16..]);
    if unique > 65536 || heights > 1 << 24 {
        return Err(invalid());
    }
    let palette = HEADER + unique * 36;
    let start = palette + heights * 4;
    if start > data.len() {
        return Err(invalid());
    }
    Ok(Some(Layout {
        start,
        count,
        palette,
    }))
}

pub(super) struct Run<'a> {
    pub first: usize,
    pub count: usize,
    pub triangle: &'a [u8],
    values: &'a [u8],
    palette: &'a [u8],
    mode: u8,
}

impl Run<'_> {
    pub fn height(&self, i: usize) -> io::Result<f32> {
        if self.mode == 3 {
            return Ok(f32::from_le_bytes(self.values.try_into().unwrap()));
        }
        let p = if self.mode == 0 { 2 * i } else { 0 };
        let q = u16::from_le_bytes([self.values[p], self.values[p + 1]]) as usize;
        let index = if self.mode == 2 { q + i } else { q };
        let bytes = self
            .palette
            .get(index * 4..index * 4 + 4)
            .ok_or_else(invalid)?;
        Ok(f32::from_le_bytes(bytes.try_into().unwrap()))
    }
}

impl Layout {
    fn run<'a>(&self, data: &'a [u8], pos: usize) -> io::Result<Run<'a>> {
        let b = &data[pos..];
        if b.len() < 8 {
            return Err(invalid());
        }
        let index = u16::from_le_bytes([b[4], b[5]]) as usize;
        let n = (b[7] & 63) as usize;
        // 0 逐格、1 常量、2 连续下标。零段长仅用于机关原值。
        let (mode, bytes, palette) = if b[7] == 0 && b[6] == 0 {
            (3, 4, &data[..0])
        } else {
            let page = self.palette + b[6] as usize * 65536 * 4;
            let mode = b[7] >> 6;
            if page >= self.start || n == 0 || mode == 3 {
                return Err(invalid());
            }
            (
                mode,
                if mode == 0 { n * 2 } else { 2 },
                &data[page..self.start.min(page + 65536 * 4)],
            )
        };
        let offset = HEADER + index * 36;
        if offset >= self.palette || b.len() < 8 + bytes {
            return Err(invalid());
        }
        Ok(Run {
            first: word(b),
            count: n.max(1),
            triangle: &data[offset..offset + 36],
            values: &b[8..8 + bytes],
            palette,
            mode,
        })
    }
}

struct Source {
    layout: Layout,
    data: Box<[u8]>,
}

struct Span {
    record: u32,
    start: u8,
    count: u8,
    skip: u8,
}

/// 八乘八个半米格共用一个位图。只留原段的偏移，不展开整张地图的逐格哈希表。
pub(super) struct Tile {
    source: Arc<Source>,
    occupied: u64,
    parts: Vec<Span>,
}

pub(super) fn locate(cell: IVec2) -> (IVec2, u8) {
    (
        IVec2::new(cell.x >> 3, -1 - (cell.y >> 3)),
        ((cell.x & 7) * 8 + (cell.y & 7)) as u8,
    )
}

impl Tile {
    fn run(&self, part: &Span) -> Run<'_> {
        self.source
            .layout
            .run(&self.source.data, part.record as usize)
            .expect("分区段已经校验")
    }

    pub fn height(&self, slot: u8) -> Option<f32> {
        if self.occupied & (1u64 << slot) == 0 {
            return None;
        }
        let part = self
            .parts
            .iter()
            .find(|p| slot.wrapping_sub(p.start) < p.count)
            .expect("支撑格缺少对应段");
        Some(
            self.run(part)
                .height(usize::from(part.skip + (slot - part.start)))
                .expect("高度索引已校验"),
        )
    }

    pub fn vertices(&self) -> Vec<[f32; 3]> {
        let mut vertices = Vec::new();
        for part in &self.parts {
            let mut data = self
                .run(part)
                .triangle
                .chunks_exact(4)
                .map(|p| f32::from_le_bytes(p.try_into().unwrap()));
            let tri: [[f32; 3]; 3] =
                std::array::from_fn(|_| std::array::from_fn(|_| data.next().unwrap()));
            if !vertices.chunks_exact(3).any(|t| t == tri) {
                vertices.extend(tri);
            }
        }
        vertices
    }
}

/// CPB1 已把连续段按桶切好。核对格号、占用位和高度下标后直接使用，不再散列每个半米格。
pub(super) fn indexed_tiles(
    data: &[u8],
    mut index: &[u8],
    [w, h]: [usize; 2],
) -> io::Result<HashMap<IVec2, Arc<Tile>>> {
    let layout = layout(data)?.ok_or_else(invalid)?;
    if layout.count > 128 * 128
        || !data[HEADER..layout.start]
            .chunks_exact(4)
            .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite())
    {
        return Err(invalid());
    }
    let source = Arc::new(Source {
        layout,
        data: data.into(),
    });
    let mut left = source.layout.count;
    let mut tiles = HashMap::new();
    while !index.is_empty() {
        let (head, rest) = index.split_at_checked(13).ok_or_else(invalid)?;
        let key = IVec2::new(
            i16::from_le_bytes(head[..2].try_into().unwrap()) as i32,
            i16::from_le_bytes(head[2..4].try_into().unwrap()) as i32,
        );
        let occupied = u64::from_le_bytes(head[4..12].try_into().unwrap());
        let n = head[12] as usize;
        if n == 0 || n > 64 || key.x < 0 || key.y >= 0 {
            return Err(invalid());
        }
        let (rows, rest) = rest.split_at_checked(n * 7).ok_or_else(invalid)?;
        index = rest;
        let mut parts = Vec::with_capacity(n);
        let mut mask = 0u64;
        let mut prev = (0, 0);
        for row in rows.chunks_exact(7) {
            let pos = word(row);
            let [start, count, skip] = [row[4], row[5], row[6]];
            if (pos, skip) <= prev
                || pos < source.layout.start
                || pos >= data.len()
                || start >= 64
                || count == 0
                || count > 8 - start % 8
            {
                return Err(invalid());
            }
            prev = (pos, skip);
            let run = source.layout.run(data, pos)?;
            let x = key.x as usize * 8 + (start / 8) as usize;
            let y = (-1 - key.y) as usize * 8 + (start % 8) as usize;
            let end = usize::from(skip) + usize::from(count);
            if x >= w
                || y + count as usize > h
                || end > run.count
                || run.first.checked_add(skip as usize) != Some(x * h + y)
            {
                return Err(invalid());
            }
            if run.mode == 0 {
                for i in skip as usize..end {
                    run.height(i)?;
                }
            } else if !run.height(end - 1)?.is_finite() {
                return Err(invalid());
            }
            let bits = ((1u64 << count) - 1) << start;
            if mask & bits != 0 {
                return Err(invalid());
            }
            mask |= bits;
            parts.push(Span {
                record: pos as u32,
                start,
                count,
                skip,
            });
        }
        left = left
            .checked_sub(mask.count_ones() as usize)
            .ok_or_else(invalid)?;
        let tile = Arc::new(Tile {
            source: source.clone(),
            occupied,
            parts,
        });
        if mask != occupied || tiles.insert(key, tile).is_some() {
            return Err(invalid());
        }
    }
    if left != 0 {
        return Err(invalid());
    }
    Ok(tiles)
}

pub(super) fn tiles(
    data: &[u8],
    w: usize,
    h: usize,
) -> io::Result<Option<HashMap<IVec2, Arc<Tile>>>> {
    let Some(layout) = layout(data)? else {
        return Ok(None);
    };
    let cells = w.checked_mul(h).ok_or_else(invalid)?;
    if data.len() > u32::MAX as usize
        || layout.count > cells
        || w > i32::MAX as usize
        || h > i32::MAX as usize
    {
        return Err(invalid());
    }
    if !data[HEADER..layout.start]
        .chunks_exact(4)
        .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite())
    {
        return Err(invalid());
    }
    let source = Arc::new(Source {
        layout,
        data: data.into(),
    });
    let mut pos = source.layout.start;
    let mut left = source.layout.count;
    let mut pages = HashMap::new();
    while pos < data.len() {
        let run = source.layout.run(data, pos)?;
        left = left.checked_sub(run.count).ok_or_else(invalid)?;
        if run.first >= cells || run.count > cells - run.first {
            return Err(invalid());
        }
        // 校验所有外部下标。连续和常量段只需核对末项，字典已整体检查。
        if run.mode == 0 {
            for i in 0..run.count {
                run.height(i)?;
            }
        } else if !run.height(run.count - 1)?.is_finite() {
            return Err(invalid());
        }
        let mut skip = 0;
        while skip < run.count {
            let id = run.first + skip;
            let (x, y) = (id / h, id % h);
            let (key, start) = locate(IVec2::new(x as i32, y as i32));
            let count = (run.count - skip).min(8 - (y & 7)).min(h - y);
            let mask = ((1u64 << count) - 1) << start;
            let page = pages.entry(key).or_insert_with(|| {
                Arc::new(Tile {
                    source: source.clone(),
                    occupied: 0,
                    parts: Vec::new(),
                })
            });
            let page = Arc::get_mut(page).expect("构造期独占分区");
            if page.occupied & mask != 0 {
                return Err(io::Error::other(format!(
                    "surfaces.bin 分区 {key} 支撑格 {id} 重复"
                )));
            }
            page.occupied |= mask;
            page.parts.push(Span {
                record: pos as u32,
                start,
                count: count as u8,
                skip: skip as u8,
            });
            skip += count;
        }
        pos += 8 + run.values.len();
    }
    if left != 0 {
        return Err(invalid());
    }
    Ok(Some(pages))
}

pub(super) fn visit(
    data: &[u8],
    mut read: impl FnMut(Run<'_>) -> io::Result<()>,
) -> io::Result<()> {
    if let Some(layout) = layout(data)? {
        let mut pos = layout.start;
        let mut left = layout.count;
        while pos < data.len() {
            let run = layout.run(data, pos)?;
            left = left.checked_sub(run.count).ok_or_else(invalid)?;
            pos += 8 + run.values.len();
            read(run)?;
        }
        if left != 0 {
            return Err(invalid());
        }
    } else {
        for row in data.chunks_exact(44) {
            read(Run {
                first: word(row),
                count: 1,
                triangle: &row[8..],
                values: &row[4..8],
                palette: &[],
                mode: 3,
            })?;
        }
    }
    Ok(())
}

pub(super) fn strip(data: &mut Vec<u8>, removed: &[u8]) -> io::Result<()> {
    if data.starts_with(super::collision::SUPPORT_INDEX) {
        return super::collision::check_removed(data, 8, removed);
    }
    let Some(layout) = layout(data)? else {
        return super::gate_frames::strip::<44>(data, removed);
    };
    if removed.is_empty() {
        return Ok(());
    }
    let mismatch = || io::Error::other("场景和机关支撑面版本不符");
    let mut expected = std::collections::HashMap::new();
    for row in removed.chunks_exact(44) {
        if expected.insert(word(row), &row[4..]).is_some() {
            return Err(mismatch());
        }
    }
    let count = layout
        .count
        .checked_sub(expected.len())
        .ok_or_else(mismatch)?;
    let mut dest = layout.start;
    let mut pos = dest;
    while pos < data.len() {
        let run = layout.run(data, pos)?;
        let len = 8 + run.values.len();
        if run.mode == 3
            && let Some(bytes) = expected.remove(&run.first)
        {
            if bytes[..4] != *run.values || bytes[4..] != *run.triangle {
                return Err(mismatch());
            }
        } else {
            if dest != pos {
                data.copy_within(pos..pos + len, dest);
            }
            dest += len;
        }
        pos += len;
    }
    if !expected.is_empty() {
        return Err(mismatch());
    }
    data[8..12].copy_from_slice(&(count as u32).to_le_bytes());
    data.truncate(dest);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_keep_gate_bits_and_check_lengths() {
        let mut buf = MAGIC.to_vec();
        buf.extend(5u32.to_le_bytes());
        buf.extend(1u32.to_le_bytes());
        buf.extend(3u32.to_le_bytes());
        buf.extend([0; 36]);
        for h in [1f32, 1.001, 1.002] {
            buf.extend(h.to_le_bytes());
        }
        buf.extend([0; 8]);
        buf.extend((-0f32).to_le_bytes());
        buf.extend([1, 0, 0, 0, 0, 0, 0, 130, 0, 0]);
        buf.extend([3, 0, 0, 0, 0, 0, 0, 66, 2, 0]);
        assert!(strip(&mut buf.clone(), &[0; 44]).is_err());
        let mut row = [0; 44];
        row[7] = 128;
        strip(&mut buf, &row).unwrap();
        let mut heights = Vec::new();
        visit(&buf, |run| {
            heights.extend((0..run.count).map(|i| run.height(i).unwrap()));
            Ok(())
        })
        .unwrap();
        assert_eq!(heights, [1., 1.001, 1.002, 1.002]);
        for i in [4, 8, 12, 16, 72, 74, 75, 76] {
            let mut bad = buf.clone();
            bad[i] = 255;
            assert!(
                visit(&bad, |run| run.height(0).map(|_| ())).is_err(),
                "损坏字段 {i}"
            );
        }
        assert!(visit(&buf[..buf.len() - 1], |_| Ok(())).is_err());
    }
}
