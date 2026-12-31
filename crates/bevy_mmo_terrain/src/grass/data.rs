//! 植被清单、连续的草簇数据与按页索引。材质、形态和光照由调用方选择。
use crate::scenery::pages::Page;
use bevy::prelude::Vec3;
use serde::Deserialize;
use std::ops::Range;

const STEM: usize = size_of::<[f32; 9]>();
const MAGIC: &[u8; 8] = b"\xff\xff\xff\xffGSP1";
type Entry = [u8; 68];

#[derive(Deserialize)]
pub struct GrassBatch {
    pub texture: u32,
    pub count: usize,
    pub mode: Option<u32>,
}

#[derive(Deserialize)]
pub struct Grass {
    pub batches: Vec<GrassBatch>,
    /// 强度、幅度、速度。
    pub wind: [f32; 3],
    pub distance: Option<f32>,
}

impl Grass {
    fn check_environment(&self) -> Result<(), String> {
        if !self.wind.iter().all(|v| v.is_finite()) || self.distance.is_some_and(|v| !v.is_finite() || v < 0.) {
            return Err(format!("grass.json 风参数 {:?} 或可见距离 {:?} 无效", self.wind, self.distance));
        }
        Ok(())
    }

    /// 检查完整文件或分区索引。分区页本体在下载时按摘要验证。
    pub fn validate_data(&self, data: &[u8]) -> Result<(), String> {
        self.check_environment()?;
        if let Some(entries) = layout(data, self.batches.iter().map(|b| b.count))? {
            for (entry, batch) in entries.iter().zip(&self.batches) {
                Span::parse(entry, batch.count)?;
            }
        }
        Ok(())
    }

    pub fn validate(&self, bytes: usize) -> Result<(), String> {
        self.check_environment()?;
        check_size(bytes, self.batches.iter().map(|b| b.count))
    }
}

impl GrassBatch {
    /// 从连续数据取出本批。长度不够时不移动游标，成功时逐条解码，不分配中间数组。
    pub fn read_stems<'a>(&self, cursor: &mut &'a [u8]) -> Result<impl ExactSizeIterator<Item = [f32; 9]> + 'a + use<'a>, String> {
        take_stems(cursor, self.count).ok_or_else(|| format!("植被 {} 数量 {}，剩余 {} 字节", self.texture, self.count, cursor.len()))
    }
}

fn check_size(bytes: usize, mut counts: impl Iterator<Item = usize>) -> Result<(), String> {
    let expected = counts.try_fold(0usize, usize::checked_add).and_then(|n| n.checked_mul(STEM));
    if expected != Some(bytes) {
        return Err(format!("grass.bin 实际 {bytes} 字节，草簇清单要求 {expected:?}"));
    }
    Ok(())
}

fn word(data: &[u8], i: usize) -> usize {
    u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize
}

pub(crate) fn layout(data: &[u8], counts: impl ExactSizeIterator<Item = usize>) -> Result<Option<&[Entry]>, String> {
    if !data.starts_with(MAGIC) {
        check_size(data.len(), counts)?;
        return Ok(None);
    }
    let (header, rest) = data.split_at_checked(16).ok_or("grass.bin 分区索引头不完整")?;
    let (entries, tail) = rest.as_chunks::<68>();
    if !tail.is_empty() || entries.len() != counts.len() || word(header, 8) != counts.len() {
        return Err(format!("grass.bin 分区索引 {} 字节，清单 {} 批", data.len(), counts.len()));
    }
    check_size(word(header, 12), counts)?;
    Ok(Some(entries))
}

pub(crate) fn take_stems<'a>(cursor: &mut &'a [u8], count: usize) -> Option<impl ExactSizeIterator<Item = [f32; 9]> + 'a + use<'a>> {
    let (chunk, rest) = cursor.split_at_checked(count.checked_mul(STEM)?)?;
    *cursor = rest;
    Some(decode(chunk))
}

fn decode(chunk: &[u8]) -> impl ExactSizeIterator<Item = [f32; 9]> + '_ {
    chunk.chunks_exact(STEM).map(|row| std::array::from_fn(|i| f32::from_le_bytes(row[4 * i..4 * i + 4].try_into().unwrap())))
}

pub(crate) struct Span {
    pub page: Page,
    range: Range<usize>,
    pub lo: Vec3,
    pub hi: Vec3,
}

impl Span {
    pub fn parse(row: &Entry, count: usize) -> Result<Self, String> {
        let page = Page { digest: row[..32].try_into().unwrap(), len: word(row, 32) };
        let offset = word(row, 36);
        let end = count.checked_mul(STEM).and_then(|n| offset.checked_add(n)).ok_or("草簇范围越界")?;
        if count == 0 || count != word(row, 40) || !offset.is_multiple_of(STEM) || end > page.len {
            return Err("草簇分区范围无效".into());
        }
        let point = |i| Vec3::from_array(std::array::from_fn(|k| f32::from_bits(word(row, i + 4 * k) as u32)));
        let (lo, hi) = (point(44), point(56));
        if !lo.is_finite() || !hi.is_finite() || !lo.cmple(hi).all() {
            return Err("草簇分区包围盒无效".into());
        }
        Ok(Self { page, range: offset..end, lo, hi })
    }

    pub fn stems<'a>(&self, page: &'a [u8]) -> impl ExactSizeIterator<Item = [f32; 9]> + 'a + use<'a> {
        decode(&page[self.range.clone()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(count: usize) -> GrassBatch {
        GrassBatch { texture: 7, count, mode: Some(2) }
    }

    #[test]
    fn raw_and_page_paths_have_identical_bits_and_boundaries() {
        let raw: Vec<_> = (0u32..18).flat_map(|i| (i.wrapping_mul(0x12345678)).to_le_bytes()).collect();
        let mut cursor = raw.as_slice();
        let first = batch(1).read_stems(&mut cursor).unwrap();
        assert!(batch(usize::MAX).read_stems(&mut cursor).is_err());
        assert!(batch(2).read_stems(&mut cursor).is_err());
        assert_eq!(cursor, &raw[STEM..]);
        let second = batch(1).read_stems(&mut cursor).unwrap();
        assert!(cursor.is_empty());
        for (i, row) in [first, second].into_iter().enumerate() {
            let mut entry = [0; 68];
            entry[32..36].copy_from_slice(&(raw.len() as u32).to_le_bytes());
            entry[36..40].copy_from_slice(&((i * STEM) as u32).to_le_bytes());
            entry[40..44].copy_from_slice(&1u32.to_le_bytes());
            let span = Span::parse(&entry, 1).unwrap();
            let bits = |a: [f32; 9]| a.map(f32::to_bits);
            assert!(span.stems(&raw).map(bits).eq(row.map(bits)));
        }
    }

    #[test]
    fn validates_page_spans_before_mesh_construction() {
        let manifest = Grass { batches: vec![batch(1)], wind: [0.; 3], distance: None };
        let mut index = MAGIC.to_vec();
        index.extend([1u32, 36].into_iter().flat_map(u32::to_le_bytes));
        index.extend([0; 32]);
        index.extend([72u32, 36, 1].into_iter().flat_map(u32::to_le_bytes));
        index.extend([0; 24]);
        manifest.validate_data(&index).unwrap();
        for n in 0..index.len() {
            assert!(manifest.validate_data(&index[..n]).is_err());
        }
        for (offset, value) in [(8, 0), (12, 72), (48, 71), (52, 1), (52, u32::MAX), (56, 0), (60, f32::NAN.to_bits()), (60, 1f32.to_bits())] {
            let mut broken = index.clone();
            broken[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(manifest.validate_data(&broken).is_err(), "offset={offset}");
        }
    }
}
