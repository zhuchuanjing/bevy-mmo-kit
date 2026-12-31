//! 场景与植被清单共用的反序列化类型。纹理来源和植被形态由调用方指定。
pub use bevy_mmo_terrain::scene_pack::{Batch, Map};
pub use bevy_mmo_terrain::grass::data::{Grass, GrassBatch};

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
