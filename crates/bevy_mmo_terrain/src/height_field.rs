//! 原件是小端 f32，HGT2 使用无损高度字典和 u16 索引差分。
use std::io;

pub fn decode(raw: &[u8], [x, z]: [usize; 2]) -> io::Result<Vec<f32>> {
    let invalid = || {
        io::Error::other(format!(
            "height.bin 网格 {x}×{z}，实际 {} 字节，版本、尺寸或高度值无效",
            raw.len()
        ))
    };
    let count = x.checked_mul(z).ok_or_else(invalid)?;
    if x < 2 || z < 2 {
        return Err(invalid());
    }
    let values: Vec<f32> = if raw.starts_with(&[255; 4]) {
        if raw.len() < 20
            || u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize != x
            || u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize != z
        {
            return Err(invalid());
        }
        match &raw[4..8] {
            b"HGT2" => {
                let entries = u32::from_le_bytes(raw[16..20].try_into().unwrap()) as usize;
                if !(1..=65536).contains(&entries) {
                    return Err(invalid());
                }
                let end = 20 + 4 * entries;
                if count.checked_mul(2).and_then(|n| n.checked_add(end)) != Some(raw.len()) {
                    return Err(invalid());
                }
                let palette = &raw[20..end];
                let (low, high) = raw[end..].split_at(count);
                let mut output = Vec::with_capacity(count);
                let mut index = 0u16;
                for (&lo, &hi) in low.iter().zip(high) {
                    index = index.wrapping_add(u16::from_le_bytes([lo, hi]));
                    let start = index as usize * 4;
                    let bits = palette.get(start..start + 4).ok_or_else(invalid)?;
                    output.push(f32::from_le_bytes(bits.try_into().unwrap()));
                }
                output
            }
            b"HGT1" if raw.len() >= 32 && count.checked_mul(2) == Some(raw.len() - 32) => {
                let low = f64::from_le_bytes(raw[16..24].try_into().unwrap());
                let step = f64::from_le_bytes(raw[24..32].try_into().unwrap());
                if !(0.0..=0.004).contains(&step) {
                    return Err(invalid());
                }
                raw[32..]
                    .chunks_exact(2)
                    .map(|p| (low + step * u16::from_le_bytes([p[0], p[1]]) as f64) as f32)
                    .collect()
            }
            _ => return Err(invalid()),
        }
    } else {
        if count.checked_mul(4) != Some(raw.len()) {
            return Err(invalid());
        }
        raw.chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
            .collect()
    };
    if !values.iter().all(|v| v.is_finite()) {
        return Err(invalid());
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_preserves_sign_and_wraps_backwards() {
        let mut buf = b"\xff\xff\xff\xffHGT2".to_vec();
        for value in [2u32, 2, 3] {
            buf.extend(value.to_le_bytes());
        }
        for value in [-2f32, -0., 0.] {
            buf.extend(value.to_le_bytes());
        }
        buf.extend([2, 255, 255, 2, 0, 255, 255, 0]);
        assert_eq!(
            decode(&buf, [2, 2])
                .unwrap()
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            [0f32, -0., -2., 0.].map(f32::to_bits)
        );
        buf[32] = 3;
        assert!(decode(&buf, [2, 2]).is_err());
        assert!(decode(&buf[..36], [2, 2]).is_err());
    }

    #[test]
    fn dimensions_and_precision_are_checked() {
        let mut buf = b"\xff\xff\xff\xffHGT1".to_vec();
        buf.extend(2u32.to_le_bytes());
        buf.extend(3u32.to_le_bytes());
        buf.extend((-1f64).to_le_bytes());
        buf.extend(0.002f64.to_le_bytes());
        buf.extend([0, 0, 1, 0, 2, 0, 3, 0, 4, 0, 255, 255]);
        assert_eq!(
            decode(&buf, [2, 3]).unwrap(),
            [-1., -0.998, -0.996, -0.994, -0.992, 130.07]
        );
        assert!(decode(&buf, [3, 2]).is_err());
        assert!(decode(&buf[..42], [2, 3]).is_err());
        buf[24..32].copy_from_slice(&0.005f64.to_le_bytes());
        assert!(decode(&buf, [2, 3]).is_err());
    }
}
