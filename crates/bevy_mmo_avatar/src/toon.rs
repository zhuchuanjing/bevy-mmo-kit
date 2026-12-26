//! 原色阶、原始透明度和描边单独绑定。模型的关节与逆绑定由两道绘制共用。
use crate::skin::Binding;
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, ColorWrites, Extent3d, Face, FrontFace, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

pub fn ramp(data: Vec<u8>, width: u32, height: u32) -> Result<Image, String> {
    let count = width.max(height).checked_ilog2().map_or(0, |n| n + 1);
    let expected: u128 = (0..count).map(|i| 4 * u128::from((width >> i).max(1)) * u128::from((height >> i).max(1))).sum();
    if width == 0 || height == 0 || expected != data.len() as u128 {
        return Err(format!("角色色阶图 {width}×{height} 的 {count} 级 RGBA 数据需要 {expected} 字节，实际 {}", data.len()));
    }
    let size = Extent3d { width, height, depth_or_array_layers: 1 };
    let mut image = Image::new_uninit(size, TextureDimension::D2, TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = count;
    image.data = Some(data);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mipmap_filter: ImageFilterMode::Nearest,
        ..ImageSamplerDescriptor::linear()
    });
    Ok(image)
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct Toon {
    #[texture(0)]
    #[sampler(1)]
    pub diffuse: Handle<Image>,
    #[texture(2)]
    #[sampler(3)]
    pub ramp: Handle<Image>,
    #[uniform(4)]
    pub params: Vec4,
    #[uniform(4)]
    pub tint: Vec4,
    #[uniform(4)]
    pub ambient: Vec4,
    #[uniform(4)]
    pub light: Vec4,
    #[texture(8)]
    pub coverage: Handle<Image>,
    #[uniform(4)]
    pub direction: Vec4,
}

impl Material for Toon {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().toon.into()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        crate::shaders::paths().shadow.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(self.params.x)
    }
    fn specialize(
        _: &MaterialPipeline,
        desc: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // 原索引保留，角色根变换的 Z 反射改变了正面绕序。
        desc.primitive.front_face = FrontFace::Cw;
        desc.primitive.cull_mode = Some(Face::Back);
        if let Some(f) = desc.fragment.as_mut() {
            f.shader_defs.push("TOON_CUTOUT".into());
        }
        Ok(())
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[uniform(3, Vec4)]
pub struct Outline {
    #[texture(0)]
    #[sampler(1)]
    pub coverage: Handle<Image>,
    #[uniform(2)]
    pub color: Vec4,
    pub width: f32,
}

impl From<&Outline> for Vec4 {
    fn from(outline: &Outline) -> Self {
        Vec4::new(outline.width, 0., 0., 0.)
    }
}

impl Material for Outline {
    fn vertex_shader() -> ShaderRef {
        crate::shaders::paths().outline.into()
    }
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().outline.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn enable_prepass() -> bool {
        false
    }
    fn enable_shadows() -> bool {
        false
    }
    fn enable_oit() -> bool {
        false
    }
    fn specialize(
        _: &MaterialPipeline,
        desc: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        desc.primitive.front_face = FrontFace::Cw;
        desc.primitive.cull_mode = Some(Face::Front);
        desc.vertex.shader_defs.push("OUTLINE_ALIGNED_WIDTH".into());
        if let Some(fragment) = desc.fragment.as_mut() {
            fragment.shader_defs.push("OUTLINE_ALIGNED_WIDTH".into());
        }
        if let Some(depth) = desc.depth_stencil.as_mut() {
            depth.depth_write_enabled = Some(true);
        }
        if let Some(f) = desc.fragment.as_mut()
            && let Some(Some(target)) = f.targets.first_mut()
        {
            target.write_mask = ColorWrites::RED | ColorWrites::GREEN | ColorWrites::BLUE;
        }
        Ok(())
    }
}

pub fn attach(binding: &Binding, commands: &mut Commands, root: Entity, bones: &[Entity], body: Handle<Toon>, edge: Handle<Outline>) -> Result<Entity, String> {
    let entity = binding.attach(commands, root, bones, body)?;
    let outline = binding.attach(commands, root, bones, edge)?;
    commands.entity(outline).insert((ChildOf(entity), bevy::light::NotShadowCaster));
    Ok(entity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_width_uses_one_aligned_uniform() {
        let outline = Outline { coverage: Handle::default(), color: Vec4::ONE, width: 0.125 };
        assert_eq!(Vec4::from(&outline), Vec4::new(0.125, 0., 0., 0.));
        assert_eq!(std::mem::size_of::<Vec4>(), 16);
    }

    #[test]
    fn ramp_keeps_every_mip_and_rejects_missing_tail() {
        let data: Vec<u8> = (0..3068).map(|i| i as u8).collect();
        let image = ramp(data.clone(), 256, 2).unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 9);
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(image.data.unwrap(), data);
        assert!(ramp(data[..3064].to_vec(), 256, 2).is_err());
    }
}
