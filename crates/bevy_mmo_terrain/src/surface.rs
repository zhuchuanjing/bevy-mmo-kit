use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, Face, FrontFace, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
};

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, PartialEq)]
#[bind_group_data(SurfaceKey)]
pub struct Surface {
    #[texture(0)]
    #[sampler(1)]
    pub diffuse: Handle<Image>,
    #[texture(2)]
    #[sampler(3)]
    pub detail: Option<Handle<Image>>,
    #[uniform(4)]
    pub params: Vec4,
    #[texture(5, dimension = "2d_array")]
    #[sampler(6)]
    pub micro: Option<Handle<Image>>,
    #[uniform(7)]
    pub tint: Vec4,
    #[texture(8)]
    pub coverage: Option<Handle<Image>>,
    pub clockwise: bool,
    /// X 为当前积雪量，W 为场景表面的接雪系数。
    #[cfg(feature = "ground-weather")]
    #[uniform(11)]
    pub snow: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(12)]
    #[sampler(13)]
    pub snow_mask: Option<Handle<Image>>,
    #[cfg(feature = "ground-weather")]
    #[uniform(11)]
    pub roof_grid: Vec4,
    #[cfg(feature = "ground-weather")]
    #[texture(14)]
    pub roof: Option<Handle<Image>>,
}
impl Surface {
    pub fn actor(diffuse: Handle<Image>, spec: Option<Handle<Image>>, coverage: Option<Handle<Image>>, cutoff: f32, clothing: bool) -> Self {
        Self {
            diffuse,
            params: Vec4::new(cutoff, if spec.is_some() { 1. } else { 0. }, if clothing { -1. } else { 0. }, 0.),
            detail: spec,
            coverage,
            clockwise: false,
            micro: None,
            tint: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            snow_mask: None,
            #[cfg(feature = "ground-weather")]
            roof_grid: Vec4::ZERO,
            #[cfg(feature = "ground-weather")]
            roof: None,
        }
    }
}
impl Material for Surface {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().surface.into()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        crate::shaders::paths().shadow.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        if self.params.z > 0. {
            AlphaMode::Blend
        } else if self.params.x > 0. {
            AlphaMode::Mask(self.params.x)
        } else {
            AlphaMode::Opaque
        }
    }
    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if key.bind_group_data.clockwise {
            descriptor.primitive.front_face = FrontFace::Cw;
            descriptor.primitive.cull_mode = Some(Face::Back);
        } else {
            descriptor.primitive.cull_mode = None;
        }
        if let Some(fragment) = descriptor.fragment.as_mut() {
            #[cfg(feature = "ground-weather")]
            fragment.shader_defs.push("WEATHER_ROOF".into());
            #[cfg(feature = "ground-weather")]
            if key.bind_group_data.snow {
                fragment.shader_defs.push("SCENERY_SNOW".into());
            }
            if key.bind_group_data.micro {
                fragment.shader_defs.push("MICRO_SURFACE".into());
            }
            if key.bind_group_data.prop_alpha {
                fragment.shader_defs.push("SURFACE_PROP_ALPHA".into());
            }
            if key.bind_group_data.coverage {
                fragment.shader_defs.push("SURFACE_COVERAGE".into());
                fragment.shader_defs.push("LEAF_COVERAGE".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceKey {
    micro: bool,
    coverage: bool,
    clockwise: bool,
    prop_alpha: bool,
    #[cfg(feature = "ground-weather")]
    snow: bool,
}

impl From<&Surface> for SurfaceKey {
    fn from(surface: &Surface) -> Self {
        Self {
            micro: surface.micro.is_some(),
            coverage: surface.coverage.is_some(),
            clockwise: surface.clockwise,
            prop_alpha: surface.params.z == 2.,
            #[cfg(feature = "ground-weather")]
            snow: surface.snow.w > 0.,
        }
    }
}
