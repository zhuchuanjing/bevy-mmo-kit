//! 离线计算原顶点的中远档索引。输入输出按批次连续排列，空档位表示沿用上一档。
#[path = "../src/lod/reduce.rs"]
mod reduce;
use std::io::{self, Read, Write};

fn main() {
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).unwrap();
    let mut words = data
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    assert!(data.len().is_multiple_of(4));
    let mut dst = io::BufWriter::new(io::stdout().lock());
    while let Some(kind) = words.next() {
        let n = words.next().unwrap() as usize;
        let m = words.next().unwrap() as usize;
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        let pos: Vec<[f32; 3]> = (0..n)
            .map(|_| {
                std::array::from_fn(|i| {
                    let v = f32::from_bits(words.next().unwrap());
                    assert!(v.is_finite());
                    lo[i] = lo[i].min(v);
                    hi[i] = hi[i].max(v);
                    v
                })
            })
            .collect();
        let extent = (0..3).map(|i| hi[i] - lo[i]).fold(0., f32::max);
        let original: Vec<_> = if kind >= 2 {
            let ids: Vec<_> = words.by_ref().take(m).collect();
            assert!(ids.len() == m && ids.iter().all(|&v| (v as usize) < n));
            ids
        } else {
            Vec::new()
        };
        let mut last = m;
        for far in [false, true] {
            let ids = match kind {
                0 | 1 => reduce::ground(&pos, far, kind == 1),
                5 => reduce::model(&pos, &original, extent, 0.009, false, far),
                2..=4 => reduce::model(
                    &pos,
                    &original,
                    extent,
                    if kind == 2 { 0.035 } else { 0.08 },
                    kind == 4,
                    far,
                ),
                _ => panic!("未知分档类型 {kind}"),
            };
            if ids.is_empty() || ids.len() * 100 > last * 94 {
                dst.write_all(&0u32.to_le_bytes()).unwrap();
                continue;
            }
            assert!(ids.len().is_multiple_of(3));
            last = ids.len();
            dst.write_all(&(last as u32).to_le_bytes()).unwrap();
            for i in ids {
                assert!((i as usize) < n);
                if n <= 65536 {
                    dst.write_all(&(i as u16).to_le_bytes()).unwrap();
                } else {
                    dst.write_all(&i.to_le_bytes()).unwrap();
                }
            }
        }
    }
    dst.flush().unwrap();
}
