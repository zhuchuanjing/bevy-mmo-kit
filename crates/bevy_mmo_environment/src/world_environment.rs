use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    light::{NotShadowCaster, NotShadowReceiver},
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
};

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub sun: Vec3,
    pub moon: Vec3,
    pub pole: Vec3,
    pub meridian: Vec3,
    pub moon_phase: f32,
    pub weather: Vec4,
    pub ground: Vec2,
    pub game_seconds: f64,
}

impl Frame {
    pub fn daylight(&self) -> f32 {
        let t = ((self.sun.y + 0.12) / 0.37).clamp(0., 1.);
        t * t * (3. - 2. * t)
    }

    pub fn sky_material(&self) -> EnvironmentSky {
        EnvironmentSky {
            sun: self.sun.extend(self.daylight()),
            moon: self.moon.extend(self.moon_phase),
            pole: self.pole.extend(self.weather.x),
            meridian: self.meridian.extend(self.weather.z),
            cloud_time: Vec4::new(self.game_seconds.rem_euclid(86400.) as f32 / 86400., self.weather.y, self.weather.w, 0.),
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct EnvironmentSky {
    #[uniform(0)]
    sun: Vec4,
    #[uniform(0)]
    moon: Vec4,
    #[uniform(0)]
    pole: Vec4,
    #[uniform(0)]
    meridian: Vec4,
    #[uniform(0)]
    cloud_time: Vec4,
}
impl Material for EnvironmentSky {
    fn vertex_shader() -> ShaderRef { crate::shaders::paths().environment_sky.into() }
    fn fragment_shader() -> ShaderRef { crate::shaders::paths().environment_sky.into() }
    fn enable_prepass() -> bool { false }
    fn enable_shadows() -> bool { false }

    fn specialize(_: &MaterialPipeline, pipeline: &mut RenderPipelineDescriptor, _: &MeshVertexBufferLayoutRef, _: MaterialPipelineKey<Self>) -> Result<(), SpecializedMeshPipelineError> {
        pipeline.primitive.cull_mode = None;
        if let Some(depth) = &mut pipeline.depth_stencil { depth.depth_write_enabled = false.into(); }
        Ok(())
    }
}

pub fn sky_mesh(meshes: &mut Assets<Mesh>, material: Handle<EnvironmentSky>) -> impl Bundle {
    (
        Mesh3d(meshes.add(Cuboid::new(2., 2., 2.))),
        MeshMaterial3d(material),
        NoFrustumCulling,
        NotShadowCaster,
        NotShadowReceiver,
    )
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct EnvironmentRain {
    #[uniform(0)]
    pub volume: Vec4,
    #[uniform(0)]
    pub motion: Vec4,
    #[uniform(0)]
    pub roof_grid: Vec4,
    #[texture(1, visibility(vertex))]
    pub roof: Option<Handle<Image>>,
}
impl Material for EnvironmentRain {
    fn vertex_shader() -> ShaderRef { crate::shaders::paths().environment_rain.into() }
    fn fragment_shader() -> ShaderRef { crate::shaders::paths().environment_rain.into() }
    fn alpha_mode(&self) -> AlphaMode { AlphaMode::Blend }
    fn enable_shadows() -> bool { false }
    fn enable_prepass() -> bool { false }
    fn specialize(_: &MaterialPipeline, pipeline: &mut RenderPipelineDescriptor, _: &MeshVertexBufferLayoutRef, _: MaterialPipelineKey<Self>) -> Result<(), SpecializedMeshPipelineError> {
        pipeline.primitive.cull_mode = None;
        Ok(())
    }
}

pub fn rain_mesh(meshes: &mut Assets<Mesh>, material: Handle<EnvironmentRain>) -> impl Bundle {
    // 额外两层仅在强降雨时显示。
    precipitation(meshes, material, 768, 3)
}

/// 由材质控制雨雪形态与强度。位置的 Y 整数部分是层号，小数部分保留随机坐标。
/// 着色器在相机周围展开四角，包围盒与投影均不使用种子坐标。
pub fn precipitation<M: Material>(
    meshes: &mut Assets<Mesh>,
    material: Handle<M>,
    drops_per_layer: u16,
    layers: u8,
) -> impl Bundle {
    let mesh = precipitation_mesh(drops_per_layer, layers);
    (Mesh3d(meshes.add(mesh)), MeshMaterial3d(material), NoFrustumCulling, NotShadowCaster, NotShadowReceiver)
}

fn precipitation_mesh(drops_per_layer: u16, layers: u8) -> Mesh {
    let count = usize::from(drops_per_layer) * usize::from(layers);
    let mut seeds = Vec::with_capacity(count * 4);
    let mut corners = Vec::with_capacity(count * 4);
    let mut indices = Indices::U16(Vec::with_capacity(count * 6));
    let mut hash = 29_u32;
    let mut roll = || {
        hash = hash.wrapping_mul(1664525).wrapping_add(1013904223);
        (hash >> 8) as f32 / 16777216.
    };
    for layer in 0..layers {
        for _ in 0..drops_per_layer {
            let base = seeds.len() as u32;
            let seed = [roll(), roll() + f32::from(layer), roll()];
            seeds.extend([seed; 4]);
            corners.extend([[0., 0.], [1., 0.], [0., 1.], [1., 1.]]);
            indices.extend([base, base + 1, base + 2, base + 2, base + 1, base + 3]);
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, seeds)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, corners)
        .with_inserted_indices(indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn indexed_drops_preserve_every_seed_corner_and_layer() {
        for (per_layer, layers) in [(480, 1), (768, 3)] {
            let mesh = precipitation_mesh(per_layer, layers);
            let count = usize::from(per_layer) * usize::from(layers);
            assert_eq!(mesh.count_vertices(), count * 4);
            let Some(Indices::U16(indices)) = mesh.indices() else { panic!("索引格式应为 U16") };
            assert_eq!(indices.len(), count * 6);
            let Some(VertexAttributeValues::Float32x3(seeds)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
            let mut hash = 29_u32;
            for (i, quad) in indices.chunks_exact(6).enumerate() {
                let mut seed = [0.; 3];
                for coord in &mut seed {
                    hash = hash.wrapping_mul(1664525).wrapping_add(1013904223);
                    *coord = (hash >> 8) as f32 / 16777216.;
                }
                seed[1] += (i / usize::from(per_layer)) as f32;
                let expected = [[0., 0.], [1., 0.], [0., 1.], [0., 1.], [1., 0.], [1., 1.]];
                for (&index, corner) in quad.iter().zip(expected) {
                    assert_eq!(seeds[index as usize], seed);
                    assert_eq!(uv[index as usize], corner);
                }
            }
        }
    }

    #[test]
    fn dense_layers_do_not_wrap_indices() {
        let mesh = precipitation_mesh(8193, 2);
        assert_eq!(mesh.indices().unwrap().iter().last(), Some(mesh.count_vertices() - 1));
    }
}
