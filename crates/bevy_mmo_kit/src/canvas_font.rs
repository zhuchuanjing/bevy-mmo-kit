//! 用宿主默认字形填充 Bevy 的 RGBA 文字图集。调用方提供字形编号与字体映射。
use bevy::{prelude::*, text::FontAtlasSet};
use std::collections::HashMap;

#[derive(Default)]
pub struct CanvasAtlas {
    painted: HashMap<AssetId<Image>, usize>,
}

impl CanvasAtlas {
    /// 图集变更时调用。每批的输入按字形、横向偏移、纵向偏移排列，输出为连续的单通道字格。
    pub fn update(
        &mut self,
        font: &Font,
        atlases: &FontAtlasSet,
        images: &mut Assets<Image>,
        font_pixels: impl Fn(f32, u32, &[u16]) -> Vec<u8>,
    ) {
        self.painted.retain(|id, _| images.contains(*id));
        let id = font.data.id() as u32;
        for (key, pages) in atlases.iter().filter(|(k, _)| k.id == id) {
            let size = f32::from_bits(key.font_size_bits);
            for page in pages {
                let done = self.painted.entry(page.texture.id()).or_default();
                let count = page.texture_atlas.textures.len();
                if *done > count {
                    *done = 0;
                }
                if *done == count {
                    continue;
                }
                let mut cells = Vec::with_capacity((count - *done) * 3);
                let mut rects = Vec::with_capacity(count - *done);
                let mut side = 1;
                for (glyph, pos) in &page.glyph_to_atlas_index {
                    if pos.glyph_index < *done {
                        continue;
                    }
                    let rect = page.texture_atlas.textures[pos.glyph_index];
                    side = side.max(rect.size().max_element());
                    cells.extend([glyph.glyph_id, (-pos.offset.x) as u16, (-pos.offset.y) as u16]);
                    rects.push(rect);
                }
                let mut image = images.get_mut(&page.texture).expect("文字图集未创建");
                let stride = image.width() as usize;
                let pixels = image.data.as_mut().unwrap();
                for (batch, dest) in cells.chunks(3 * 128).zip(rects.chunks(128)) {
                    let mask = font_pixels(size, side, batch);
                    let side = side as usize;
                    assert_eq!(mask.len(), dest.len() * side * side);
                    for (cell, rect) in mask.chunks_exact(side * side).zip(dest) {
                        for (row, y) in (rect.min.y..rect.max.y).enumerate() {
                            let start = 4 * (y as usize * stride + rect.min.x as usize);
                            let len = rect.width() as usize;
                            for (pixel, &alpha) in pixels[start..start + 4 * len].chunks_exact_mut(4).zip(&cell[row * side..]) {
                                pixel.copy_from_slice(&[255, 255, 255, alpha]);
                            }
                        }
                    }
                }
                *done = count;
            }
        }
    }
}
