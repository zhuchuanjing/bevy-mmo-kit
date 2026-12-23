use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    light::{NotShadowCaster, NotShadowReceiver},
    mesh::{MeshVertexBufferLayoutRef, PrimitiveTopology},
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
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    let mut seeds = Vec::with_capacity(2304 * 6);
    let mut corners = Vec::with_capacity(2304 * 6);
    let mut hash = 29_u32;
    let mut roll = || {
        hash = hash.wrapping_mul(1664525).wrapping_add(1013904223);
        (hash >> 8) as f32 / 16777216.
    };
    // 额外两层仅在强降雨时显示。整数部分是雨层，分数部分保留原始随机坐标。
    for i in 0..2304 {
        let seed = [roll(), roll() + (i / 768) as f32, roll()];
        for corner in [[0., 0.], [1., 0.], [0., 1.], [0., 1.], [1., 0.], [1., 1.]] {
            seeds.push(seed);
            corners.push(corner);
        }
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, seeds);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, corners);
    (Mesh3d(meshes.add(mesh)), MeshMaterial3d(material), NoFrustumCulling, NotShadowCaster, NotShadowReceiver)
}
