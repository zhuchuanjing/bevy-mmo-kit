// 共享的原创微表面材质。四通道分别保存切面斜率、粗糙度和微遮蔽。
use bevy::{
    prelude::*,
    render::render_resource::TextureFormat,
};
const SIZE: u32 = 1024;

fn cell(x: i32, y: i32, period: i32, seed: u32) -> f32 {
    let mut hash = (x.rem_euclid(period) as u32).wrapping_mul(0x68bc21eb) ^ (y.rem_euclid(period) as u32).wrapping_mul(0x02e5be93) ^ seed;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7feb352d);
    hash ^= hash >> 15;
    (hash >> 8) as f32 / 16_777_215.
}

fn noise(uv: Vec2, period: i32, seed: u32) -> f32 {
    let p = uv * period as f32;
    let base = p.floor().as_ivec2();
    let f = p - p.floor();
    let w = f * f * (3. - 2. * f);
    let at = |i, j| cell(base.x + i, base.y + j, period, seed);
    at(0, 0).lerp(at(1, 0), w.x).lerp(at(0, 1).lerp(at(1, 1), w.x), w.y)
}

// 生成可平铺的叶片高度数据。叶尖、主脉和叶缘各有高度，原地表底色与权重仍由场景图提供。
fn leaf_relief(size: usize) -> Vec<f32> {
    const GRID: i32 = 16;
    let tile = size as f32 / GRID as f32;
    let mut relief = vec![0.0_f32; size * size];
    for y in 0..GRID {
        for x in 0..GRID {
            let random = |seed| cell(x, y, GRID, seed);
            let center = (Vec2::new(x as f32, y as f32) + Vec2::new(0.13 + 0.74 * random(372), 0.13 + 0.74 * random(449))) * tile;
            let length = tile * (0.29 + 0.24 * random(41));
            let width = length * (0.32 + 0.25 * random(672));
            let axis = Vec2::from_angle(random(113) * std::f32::consts::TAU);
            let cross = axis.perp();
            let extent = Vec2::splat(length.ceil());
            let min = (center - extent).floor().as_ivec2();
            let max = (center + extent).ceil().as_ivec2();
            for py in min.y..max.y {
                for px in min.x..max.x {
                    let offset = Vec2::new(px as f32 + 0.5, py as f32 + 0.5) - center;
                    let along = offset.dot(axis).abs() / length;
                    let across = offset.dot(cross).abs() / width;
                    let edge = (1. - along * along - across * (0.76 + 0.30 * along)).clamp(0., 1.);
                    let center_vein = (1. - across * 10.).max(0.) * (1. - along).max(0.);
                    let height = edge.min(0.24) * 1.7 + edge * (0.20 + 0.11 * center_vein);
                    let at = py.rem_euclid(size as i32) as usize * size + px.rem_euclid(size as i32) as usize;
                    relief[at] = relief[at].max(height);
                }
            }
        }
    }
    relief
}

pub fn bake(images: &mut Assets<Image>) -> Handle<Image> {
    let size = SIZE as usize;
    let center = |x: usize, y: usize| (Vec2::new(x as f32, y as f32) + 0.5) / SIZE as f32;
    let detail = crate::terrain::detail_preview();
    let leaf = if detail { leaf_relief(size) } else { Vec::new() };
    let layer_count = if detail { 4 } else { 3 };
    let mut layers = image::RgbaImage::new(SIZE, layer_count * SIZE);
    let mut heights = vec![0.; size * size];
    for layer in 0..layer_count {
        for y in 0..size {
            for x in 0..size {
                let uv = center(x, y);
                let n = |scale| noise(uv, scale, 2909 + 73691 * layer);
                let coarse = n(16);
                let grains = n(113);
                let fine = n(229);
                let surface = match layer {
                    0 => 0.35 * coarse + 0.26 * n(54) + 0.25 * grains + 0.14 * fine,
                    1 => 0.28 * coarse + 0.33 * n(43) + 0.29 * grains + 0.1 * fine,
                    2 => {
                        let phase = (uv.x * 64. + n(16) * 0.9) * std::f32::consts::TAU;
                        0.31 * phase.sin().abs() + 0.34 * n(32) + 0.23 * grains + 0.12 * fine
                    }
                    _ => 0.22 * n(57) + 0.22 * grains + 0.14 * fine + 0.72 * leaf[y * size + x],
                };
                heights[y * size + x] = surface;
            }
        }
        for y in 0..size {
            for x in 0..size {
                let at = |u: usize, v: usize| heights[(v % size) * size + (u % size)];
                let dx = at(x + 1, y) - at(x + size - 1, y);
                let dy = at(x, y + 1) - at(x, y + size - 1);
                let surface = at(x, y);
                let roughness = [0.7, 0.83, 0.77, 0.80][layer as usize] + (0.5 - surface) * 0.3;
                let occlusion = if layer == 3 { 0.72 + surface * 0.35 } else { 0.77 + surface * 0.23 };
                let encode = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
                layers.put_pixel(
                    x as u32,
                    y as u32 + SIZE * layer,
                    image::Rgba([encode(0.5 + 2.2 * dx), encode(0.5 + 2.2 * dy), encode(roughness), encode(occlusion)]),
                );
            }
        }
    }
    bevy_mmo_core::texture::mip_texture(images, layers, layer_count, TextureFormat::Rgba8Unorm, 4, None)
}

