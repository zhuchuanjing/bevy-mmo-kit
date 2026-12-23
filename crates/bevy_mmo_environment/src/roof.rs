//! 将游戏标记的静态屋顶投影到世界 XZ 平面。最高遮挡面以上仍能接雪。
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// xy 是世界坐标的左下界，zw 是每米格数。零表示露天场景。
#[derive(Resource, Default)]
pub struct WeatherRoof {
    pub grid: Vec4,
    pub image: Option<Handle<Image>>,
}

/// 每格以 1/32 米精度保存最高顶面。0 表示没有屋顶。
pub struct RoofBuilder {
    grid: Vec4,
    size: UVec2,
    heights: Vec<u16>,
}

impl RoofBuilder {
    pub fn new(min_xz: Vec2, size: Vec2, cell: f32) -> Self {
        assert!(
            min_xz.is_finite()
                && size.is_finite()
                && size.min_element() > 0.
                && cell.is_finite()
                && cell > 0.
        );
        let extent = (size / cell).ceil().as_uvec2();
        assert!(extent.max_element() <= 8192, "屋顶高度图过大 {extent:?}");
        let scale = extent.as_vec2() / size;
        Self {
            grid: Vec4::new(min_xz.x, min_xz.y, scale.x, scale.y),
            size: extent,
            heights: vec![0; (extent.x * extent.y) as usize],
        }
    }

    /// 输入已经变换到世界空间的静态三角网格，保留天井和檐口轮廓。
    pub fn add_mesh(&mut self, mesh: &Mesh) {
        let vertices = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|v| v.as_float3())
            .expect("屋顶需要三维位置");
        let mut indices = mesh.indices().expect("屋顶需要三角形索引").iter();
        while let (Some(a), Some(b), Some(c)) = (indices.next(), indices.next(), indices.next()) {
            self.add_triangle([a, b, c].map(|i| Vec3::from(vertices[i])));
        }
    }

    pub fn add_triangle(&mut self, vertices: [Vec3; 3]) {
        let [a, b, c] = vertices.map(|v| (v.xz() - self.grid.xy()) * self.grid.zw());
        let ab = b - a;
        let ac = c - a;
        let det = ab.perp_dot(ac);
        if det.abs() < 0.0001 {
            return;
        }
        let start = (a.min(b).min(c) - Vec2::splat(0.5)).ceil().as_uvec2();
        let end = (a.max(b).max(c) + Vec2::splat(0.5))
            .floor()
            .as_uvec2()
            .min(self.size);
        let [h, i, j] = vertices.map(|v| v.y);
        for y in start.y..end.y {
            for x in start.x..end.x {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
                let u = p.perp_dot(ac) / det;
                let v = ab.perp_dot(p) / det;
                if u.min(v) >= -0.00001 && u + v <= 1.00001 {
                    let level = h + (i - h) * u + (j - h) * v;
                    let value = ((level * 32.).round() + 32768.).clamp(1., 65535.) as u16;
                    let cell = &mut self.heights[(y * self.size.x + x) as usize];
                    *cell = (*cell).max(value);
                }
            }
        }
    }

    pub fn finish(self, images: &mut Assets<Image>) -> WeatherRoof {
        if self.heights.iter().all(|&v| v == 0) {
            return WeatherRoof::default();
        }
        let data = self.heights.iter().flat_map(|v| v.to_le_bytes()).collect();
        let image = Image::new(
            Extent3d {
                width: self.size.x,
                height: self.size.y,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            TextureFormat::Rg8Unorm,
            RenderAssetUsages::default(),
        );
        WeatherRoof {
            grid: self.grid,
            image: Some(images.add(image)),
        }
    }
}

impl WeatherRoof {
    /// 供室内环境声等使用。与着色器一样取格心值，檐面保留半米坡度容差。
    pub fn sheltered(&self, images: &Assets<Image>, point: Vec3) -> bool {
        let Some(image) = self.image.as_ref().and_then(|h| images.get(h)) else {
            return false;
        };
        let p = (point.xz() - self.grid.xy()) * self.grid.zw();
        if p.min_element() < 0. || p.x >= image.width() as f32 || p.y >= image.height() as f32 {
            return false;
        }
        let i = (p.y as usize * image.width() as usize + p.x as usize) * 2;
        let data = image.data.as_ref().expect("屋顶数据需要保留在主世界");
        let value = u16::from_le_bytes([data[i], data[i + 1]]);
        value != 0 && (value as f32 - 32768.) / 32. > point.y + 0.5
    }
}

#[test]
fn sloping_roof_keeps_openings_and_highest_surface() {
    let mut builder = RoofBuilder::new(Vec2::new(-2., -4.), Vec2::new(5., 4.), 0.5);
    let mut images = Assets::default();
    let tri = [
        Vec3::new(-2., 2., -4.),
        Vec3::new(2., 6., -4.),
        Vec3::new(-2., 2., 0.),
    ];
    builder.add_triangle(tri);
    builder.add_triangle(tri.map(|v| v - Vec3::Y));
    let roof = builder.finish(&mut images);
    assert!(roof.sheltered(&images, Vec3::new(0., 3., -3.)));
    assert!(!roof.sheltered(&images, Vec3::new(0., 4., -3.)));
    assert!(!roof.sheltered(&images, Vec3::new(1., 0., -1.)));
    assert!(!roof.sheltered(&images, Vec3::new(-2.1, 0., -3.)));
    assert!(!WeatherRoof::default().sheltered(&images, Vec3::ZERO));
}
