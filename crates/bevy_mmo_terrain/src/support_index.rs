//! 静态支撑面。三角形原样保存，同一三角形覆盖的连续格共用段头。
//! 段长为零表示单个精确格，机关移除仍按 44 字节原记录逐字节匹配。
use std::io;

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
            assert!(visit(&bad, |run| run.height(0).map(|_| ())).is_err(), "损坏字段 {i}");
        }
        assert!(visit(&buf[..buf.len() - 1], |_| Ok(())).is_err());
    }
}
