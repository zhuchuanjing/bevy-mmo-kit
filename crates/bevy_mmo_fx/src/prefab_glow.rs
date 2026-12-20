//! GlowEffectA_Add_After 层。原件共用材质的节点也可能各有一条偏移曲线。
use crate::prefab::{PlaybackTime, Prefab};
use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    platform::time::Instant,
    prelude::*,
    render::render_resource::{AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor, SpecializedMeshPipelineError},
    shader::ShaderRef,
};
use std::{collections::HashMap, sync::Arc};

#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(GlowKey)]
pub struct Glow {
    #[texture(0)]
    #[sampler(1)]
    pub image: Handle<Image>,
    #[texture(2)]
    pub mask: Handle<Image>,
    #[uniform(3)]
    pub tint: Vec4,
    #[uniform(4)]
    pub adjustment: Vec4,
    #[uniform(5)]
    pub st: Vec4,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlowKey {
    screen: bool,
}

impl From<&Glow> for GlowKey {
    fn from(glow: &Glow) -> Self {
        Self { screen: glow.adjustment.z < 0. }
    }
}

impl Material for Glow {
    fn fragment_shader() -> ShaderRef {
        crate::shaders::paths().prefab_glow.into()
    }
    fn alpha_mode(&self) -> AlphaMode {
        if self.adjustment.z > 0. { AlphaMode::Blend } else { AlphaMode::Add }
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
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        desc.primitive.cull_mode = None;
        if key.bind_group_data.screen
            && let Some(target) = desc.fragment.as_mut().and_then(|f| f.targets.first_mut()).and_then(Option::as_mut)
        {
            // One, OneMinusSrcColor。只写颜色，保留目标透明度。
            target.blend = Some(BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::One, dst_factor: BlendFactor::OneMinusSrc, operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add,
                },
            });
        }
        Ok(())
    }
}

pub struct GlowPass {
    graph: Arc<Prefab>,
    parts: Vec<(usize, Handle<Mesh>, Glow)>,
}

#[derive(Component)]
pub struct Playback {
    graph: Arc<Prefab>,
    targets: Vec<(usize, Entity, Option<Handle<Glow>>)>,
    time: PlaybackTime,
}

impl Playback {
    pub fn animate_nodes(commands: &mut Commands, graph: Arc<Prefab>, nodes: &[Entity]) {
        let targets: Vec<_> = graph.animated().map(|i| (i, nodes[i], None)).collect();
        if !targets.is_empty() {
            commands.entity(nodes[0]).insert(Self { graph, targets, time: PlaybackTime::new(None) });
        }
    }
}

impl GlowPass {
    pub fn prepare(graph: Arc<Prefab>, meshes: &mut Assets<Mesh>, images: &HashMap<u32, (Handle<Image>, Handle<Image>)>) -> Result<Self, String> {
        graph.validate()?;
        let mut unique = HashMap::new();
        let mut parts = Vec::new();
        for (i, node) in graph.nodes.iter().enumerate() {
            let (Some(id), Some(geometry)) = (node.material, node.mesh) else { continue };
            let surface = &graph.materials[&id];
            if !matches!(surface.shader.as_str(), "GlowEffectA_Add_After" | "GlowEffectA_Add" | "GlowEffectA_Alpha" | "Particle Add") {
                continue;
            }
            let (image, mask) = images.get(&surface.texture).ok_or_else(|| format!("{} 缺少特效颜色或遮罩 {}", node.name, surface.texture))?;
            let tint = surface.tint.ok_or_else(|| format!("{} 缺少 color1", node.name))?;
            let alpha = if surface.shader == "GlowEffectA_Alpha" { 1. } else { 0. };
            let adjustment = Vec4::new(surface.gain, surface.contrast, alpha, 0.);
            let st = graph.pose(i, 0.).1;
            if !tint.is_finite() || !adjustment.is_finite() || !st.is_finite() {
                return Err(format!("{} 光效参数无效", node.name));
            }
            let mesh = unique.entry(geometry).or_insert_with(|| meshes.add(graph.mesh(geometry)));
            parts.push((i, mesh.clone(), Glow { image: image.clone(), mask: mask.clone(), tint, adjustment, st }));
        }
        if parts.is_empty() {
            return Err("预制体没有加法发光层".into());
        }
        Ok(Self { graph, parts })
    }

    /// parent 已经包含坐标系变换。原始节点编号供折射层和发射器挂接。
    pub fn spawn(&self, commands: &mut Commands, parent: Entity, materials: &mut Assets<Glow>) -> Vec<Entity> {
        self.spawn_at(commands, parent, materials, None)
    }

    pub fn spawn_at(&self, commands: &mut Commands, parent: Entity, materials: &mut Assets<Glow>, started: Option<Instant>) -> Vec<Entity> {
        let time = PlaybackTime::new(started);
        let nodes = self.graph.hierarchy(commands, parent, time.elapsed);
        let mut animated = HashMap::new();
        for (i, mesh, template) in &self.parts {
            let mut material = template.clone();
            if time.elapsed != 0. { material.st = self.graph.pose(*i, time.elapsed).1; }
            self.graph.apply_tint(*i, time.elapsed, &mut material.tint);
            let handle = materials.add(material);
            commands.entity(nodes[*i]).insert((Mesh3d(mesh.clone()), MeshMaterial3d(handle.clone())));
            animated.insert(*i, handle);
        }
        let targets = self.graph.animated().map(|i| (i, nodes[i], animated.remove(&i))).collect();
        commands.entity(nodes[0]).insert(Playback { graph: self.graph.clone(), targets, time });
        nodes
    }
}

pub fn advance(time: Res<Time>, mut instances: Query<&mut Playback>, mut transforms: Query<&mut Transform>, mut materials: ResMut<Assets<Glow>>) {
    for mut instance in &mut instances {
        instance.time.advance(time.delta_secs_f64());
        for (index, entity, handle) in &instance.targets {
            let (pose, st) = instance.graph.pose(*index, instance.time.elapsed);
            if let Ok(mut transform) = transforms.get_mut(*entity) {
                *transform = pose;
            }
            if let Some(mut material) = handle.as_ref().and_then(|h| materials.get_mut(h)) {
                material.st = st;
                instance.graph.apply_tint(*index, instance.time.elapsed, &mut material.tint);
            }
        }
    }
}
