//! 场景与植被清单共用的反序列化类型。纹理来源和植被形态由调用方指定。
pub use bevy_mmo_terrain::scene_pack::{Batch, Map};
use serde::Deserialize;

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
    /// 分块文件仅含空间索引。清单按原始草簇总长度核对，分区再逐项检查片段。
    pub fn validate_data(&self, data: &[u8]) -> Result<(), String> {
        if data.starts_with(b"\xff\xff\xff\xffGSP1") {
            if data.len() < 16 || (data.len()-16) % 68 != 0 || (data.len()-16) / 68 != self.batches.len()
                || u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize != self.batches.len() {
                return Err(format!("grass.bin 分区索引 {} 字节，清单 {} 批", data.len(), self.batches.len()));
            }
            self.validate(u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize)
        } else {
            self.validate(data.len())
        }
    }

    pub fn validate(&self, bytes: usize) -> Result<(), String> {
        if !self.wind.iter().all(|v| v.is_finite()) || self.distance.is_some_and(|v| !v.is_finite() || v < 0.) {
            return Err(format!("grass.json 风参数 {:?} 或可见距离 {:?} 无效", self.wind, self.distance));
        }
        let expected = self.batches.iter().try_fold(0usize, |total, b| total.checked_add(b.count))
            .and_then(|n| n.checked_mul(36));
        if expected != Some(bytes) {
            return Err(format!("grass.bin 实际 {bytes} 字节，草簇清单要求 {expected:?}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grass_blocks_are_nine_floats() {
        let mut grass = Grass { batches: vec![GrassBatch { texture: 1, count: 2, mode: None }], wind: [0.; 3], distance: None };
        assert!(grass.validate(72).is_ok());
        assert!(grass.validate(71).is_err());
        grass.batches[0].count = usize::MAX;
        assert!(grass.validate(0).is_err());
    }
}
