//! LOD1 目录位于主包末尾，原始批的顶点和面仍只由 MSP1 解码一次。
use super::{Page, Pages, number, take};

pub(super) struct Directory<'a> {
    pub props: &'a [u8],
    terrain: &'a [u8],
    pages: Vec<Page>,
}

impl<'a> Directory<'a> {
    pub fn read(bytes: &mut &'a [u8]) -> Result<Option<Self>, String> {
        if !bytes.ends_with(b"LOD1") {
            return Ok(None);
        }
        let end = bytes.len().checked_sub(8).ok_or("LOD1 尾部缺失")?;
        let len = number(&mut &bytes[end..])?;
        let start = end.checked_sub(len).ok_or("LOD1 目录长度越界")?;
        let mut src = &bytes[start..end];
        *bytes = &bytes[..start];
        if take(&mut src, 4)? != b"LOD1" {
            return Err("LOD1 目录头错误".into());
        }
        let batches = number(&mut src)?;
        let tiles = number(&mut src)?;
        let count = number(&mut src)?;
        if count > tiles || bytes.len() < 8 || number(&mut &bytes[4..])? != batches {
            return Err("LOD1 批次或地形块数量错误".into());
        }
        let mut pages = Vec::new();
        for _ in 0..count {
            pages.push(Page {
                digest: take(&mut src, 32)?.try_into().unwrap(),
                len: number(&mut src)?,
            });
        }
        let props = take(&mut src, batches.checked_mul(8).ok_or("LOD1 批次长度溢出")?)?;
        if tiles.checked_mul(8) != Some(src.len()) {
            return Err("LOD1 地形索引长度错误".into());
        }
        Ok(Some(Self {
            props,
            terrain: src,
            pages,
        }))
    }
}

/// 按客户端实际地形切块选取一列索引。页面到达前不创建网格。
#[derive(Clone)]
pub struct TerrainLod(Vec<Option<(Page, u32)>>, bool);

impl TerrainLod {
    pub fn read(mut core: &[u8], compact: bool) -> Result<Self, String> {
        let dir = Directory::read(&mut core)?.ok_or("scenery.bin 缺少 LOD1 目录")?;
        if !core.starts_with(b"MSP1") && !core.starts_with(b"MSP2") {
            return Err("地形分档缺少地物主包".into());
        }
        // 调用端据实际网格确定分块大小和数量，避免依赖地图名称。
        let mut entries = Vec::new();
        for mut row in dir.terrain.chunks_exact(8) {
            let page = number(&mut row)?;
            let offset = number(&mut row)?;
            entries.push(if page == u32::MAX as usize && offset == page {
                None
            } else {
                let key = *dir.pages.get(page).ok_or("LOD1 地形页编号错误")?;
                if key.len < 8 || offset > key.len - 8 {
                    return Err("LOD1 地形偏移错误".into());
                }
                Some((key, offset as u32))
            });
        }
        // 先保留切片选择参数，交给 into_tiles 在知道网格尺寸时完成选择。
        Ok(Self(entries, compact))
    }

    pub(crate) fn into_tiles(
        self,
        [nx, nz]: [usize; 2],
    ) -> impl Iterator<Item = Option<(Page, u32)>> {
        let n = (nx - 1).div_ceil(32) * (nz - 1).div_ceil(32);
        let wide = (nx - 1).div_ceil(64) * (nz - 1).div_ceil(64);
        assert_eq!(self.0.len(), 2 * n + wide, "LOD1 与实际地形网格不符");
        let range = if crate::batch::terrain_enabled() {
            2 * n..2 * n + wide
        } else if self.1 {
            n..2 * n
        } else {
            0..n
        };
        self.0.into_iter().skip(range.start).take(range.len())
    }
}

/// 单个地形块或原始模型的一对索引。没有通过误差和收益门槛时沿用上一档。
pub(crate) fn read_levels(
    source: Option<(Page, u32)>,
    pages: &Pages,
    vertices: usize,
    count: usize,
) -> Result<[Vec<u32>; 2], String> {
    let mut levels = [Vec::new(), Vec::new()];
    let Some((page, offset)) = source else {
        return Ok(levels);
    };
    let mut bytes = pages
        .get(&page)
        .and_then(|b| b.get(offset as usize..))
        .ok_or("LOD1 分区缺失或越界")?;
    let width = if vertices <= 65536 { 2 } else { 4 };
    let mut last = count;
    for out in &mut levels {
        let n = number(&mut bytes)?;
        if n == 0 {
            continue;
        }
        if n >= last || !n.is_multiple_of(3) {
            return Err(format!("LOD1 索引数量 {n}，上一档 {last}"));
        }
        last = n;
        let raw = take(&mut bytes, n.checked_mul(width).ok_or("LOD1 索引长度溢出")?)?;
        out.reserve_exact(n);
        for pair in raw.chunks_exact(width) {
            let index = if width == 2 {
                u16::from_le_bytes(pair.try_into().unwrap()) as u32
            } else {
                u32::from_le_bytes(pair.try_into().unwrap())
            };
            if index as usize >= vertices {
                return Err(format!("LOD1 顶点 {index} 越界，顶点数 {vertices}"));
            }
            out.push(index);
        }
    }
    Ok(levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_splits_grid_variants_and_rejects_broken_offsets() {
        let mut raw = b"MSP1".to_vec();
        raw.extend([0u8; 12]);
        let start = raw.len();
        raw.extend(b"LOD1");
        for n in [0u32, 3, 1] {
            raw.extend(n.to_le_bytes());
        }
        raw.extend([7u8; 32]);
        raw.extend(90u32.to_le_bytes());
        let first = raw.len();
        for offset in [10u32, 30, 50] {
            raw.extend(0u32.to_le_bytes());
            raw.extend(offset.to_le_bytes());
        }
        raw.extend(((raw.len() - start) as u32).to_le_bytes());
        raw.extend(b"LOD1");
        for compact in [false, true] {
            let mut tiles = TerrainLod::read(&raw, compact)
                .unwrap()
                .into_tiles([33, 33]);
            let (page, offset) = tiles.next().unwrap().unwrap();
            let expected = if crate::batch::terrain_enabled() {
                50
            } else if compact {
                30
            } else {
                10
            };
            assert_eq!(offset, expected);
            assert_eq!(page.len, 90);
            assert!(tiles.next().is_none());
        }
        raw[first + 4] = 88;
        assert!(TerrainLod::read(&raw, false).is_err());
        raw.truncate(raw.len() - 1);
        assert!(TerrainLod::read(&raw, false).is_err());
    }

    #[test]
    fn indices_use_original_vertices_and_check_every_level() {
        for n in [100, 65536, 65537] {
            let mut raw = Vec::new();
            for row in [vec![0u32, 2, 1, 1, 2, 3], vec![0, 2, 3]] {
                raw.extend((row.len() as u32).to_le_bytes());
                for i in row {
                    if n > 65536 {
                        raw.extend(i.to_le_bytes());
                    } else {
                        raw.extend((i as u16).to_le_bytes());
                    }
                }
            }
            let page = Page {
                digest: [0; 32],
                len: raw.len(),
            };
            let mut pages = Pages::from([(page, raw.into())]);
            let src = Some((page, 0));
            let ids = read_levels(src, &pages, n, 9).unwrap();
            assert_eq!(ids[0], [0, 2, 1, 1, 2, 3]);
            assert_eq!(ids[1], [0, 2, 3]);
            assert!(read_levels(src, &pages, n, 6).is_err());
            *std::sync::Arc::make_mut(pages.get_mut(&page).unwrap()).last_mut().unwrap() = 255;
            assert!(read_levels(src, &pages, if n == 65536 { 60000 } else { n }, 9).is_err());
            std::sync::Arc::make_mut(pages.get_mut(&page).unwrap()).pop();
            assert!(read_levels(src, &pages, n, 9).is_err());
        }
    }
}
