//! 原件是小端 f32，运行包按各图高度范围映射到 u16。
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
        if raw.len() < 32
            || !raw.starts_with(b"\xff\xff\xff\xffHGT1")
            || u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize != x
            || u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize != z
            || count.checked_mul(2) != Some(raw.len() - 32)
        {
            return Err(invalid());
        }
        let low = f64::from_le_bytes(raw[16..24].try_into().unwrap());
        let step = f64::from_le_bytes(raw[24..32].try_into().unwrap());
        if !(0.0..=0.004).contains(&step) {
            return Err(invalid());
        }
        raw[32..]
            .chunks_exact(2)
            .map(|p| (low + step * u16::from_le_bytes([p[0], p[1]]) as f64) as f32)
            .collect()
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
