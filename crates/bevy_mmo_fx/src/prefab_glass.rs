//! 原预制体的屏幕空间折射。使用原始扰动数据和逐级遮罩，复用辉光挂点。
use crate::prefab::{Prefab, Surface};
use bevy::{
    asset::RenderAssetUsages,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct Glass {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
    #[texture(2)]
    mask: Handle<Image>,
    #[texture(3)]
    bump: Handle<Image>,
    #[uniform(4)]
    st: Vec4,
    #[uniform(5)]
    bump_st: Vec4,
    #[uniform(6)]
    adjustment: Vec4,
}

impl Glass {
    pub fn prepare(src: &Surface, images: impl FnOnce(u32, u32) -> Result<(Handle<Image>, Handle<Image>, Handle<Image>), String>) -> Result<Self, String> {
        let (Some(bump_id), Some(bump_st), Some(amount), Some(alpha)) = (src.bump, src.bump_st, src.amount, src.alpha) else {
            return Err("缺少折射参数".into());
        };
        let adjustment = Vec4::new(src.gain, src.contrast, amount, alpha);
        if !adjustment.is_finite() || !src.st.is_finite() || !bump_st.is_finite() {
            return Err("折射参数无效".into());
        }
        let (image, mask, bump) = images(src.texture, bump_id)?;
        Ok(Self { image, mask, bump, st: src.st, bump_st, adjustment })
    }
}

impl Material for Glass {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().prefab_glass.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
    fn reads_view_transmission_texture(&self) -> bool {
        true
    }
    fn enable_shadows() -> bool {
        false
    }
    fn enable_prepass() -> bool {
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
        desc.primitive.cull_mode = None;
        Ok(())
    }
}

pub fn distortion(raw: Vec<u8>, size: u32) -> Result<Image, String> {
    if !size.is_power_of_two() {
        return Err(format!("折射贴图边长错误 {size}"));
    }
    let count = size.ilog2() + 1;
    let expected = (0..count).map(|m| u64::from(size >> m).pow(2) * 4).sum::<u64>();
    if raw.len() as u64 != expected {
        return Err(format!("折射贴图 {size} 共 {count} 级应有 {expected} 字节，实际 {}", raw.len()));
    }
    let mut result =
        Image::new_uninit(Extent3d { width: size, height: size, depth_or_array_layers: 1 }, TextureDimension::D2, TextureFormat::Rgba8Unorm, RenderAssetUsages::RENDER_WORLD);
    result.texture_descriptor.mip_level_count = count;
    result.data = Some(raw);
    Ok(result)
}

pub struct GlassPass(usize, Handle<Mesh>, Handle<Glass>);

impl GlassPass {
    pub fn prepare(
        graph: &Prefab,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<Glass>,
        mut images: impl FnMut(u32, u32) -> Result<(Handle<Image>, Handle<Image>, Handle<Image>), String>,
    ) -> Result<Self, String> {
        graph.validate()?;
        let mut glass = None;
        for (i, node) in graph.nodes.iter().enumerate() {
            let (Some(id), Some(geometry)) = (node.material, node.mesh) else { continue };
            let src = &graph.materials[&id];
            if src.shader != "XYGlass" {
                continue;
            }
            if glass.is_some() {
                return Err(format!("{} 折射层数不符", node.name));
            }
            let mat = materials.add(Glass::prepare(src, &mut images).map_err(|error| format!("{} {error}", node.name))?);
            glass = Some(Self(i, meshes.add(graph.mesh(geometry)), mat));
        }
        glass.ok_or_else(|| "缺少 XYGlass 折射层".into())
    }
    pub fn spawn(&self, commands: &mut Commands, nodes: &[Entity]) {
        commands.entity(nodes[self.0]).insert((Mesh3d(self.1.clone()), MeshMaterial3d(self.2.clone())));
    }
}
