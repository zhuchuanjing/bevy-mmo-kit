//! 同一观察者的草丛和树冠共享接触信息。只在其余向量逐位相同时复用绑定 4。
use super::{Grass, PlantKey};
use bevy::{
    asset::RenderAssetUsages,
    ecs::system::{SystemParamItem, lifetimeless::SRes},
    prelude::*,
    render::{
        render_asset::RenderAssets,
        render_resource::{
            AsBindGroup, AsBindGroupError, BindGroupBuilder, BindGroupLayout, BindGroupLayoutEntry,
            BindingType, BufferBindingType, BufferInitDescriptor, BufferUsages, ShaderStages,
            ShaderType, UnpreparedBindingResource, encase,
        },
        renderer::RenderDevice,
        storage::{GpuShaderBuffer, ShaderBuffer},
        texture::{FallbackImage, GpuImage},
    },
};
use std::sync::{Arc, OnceLock, Weak};

const ROWS: usize = if cfg!(feature = "ground-weather") { 41 } else { 39 };
type Key = [[u32; 4]; ROWS - 37];

#[derive(Debug)]
struct Binding {
    key: Key,
    buffer: OnceLock<Handle<ShaderBuffer>>,
}

#[derive(Clone, Debug)]
pub(super) struct ContactUniform {
    pub(super) values: [Vec4; 37],
    binding: Option<Arc<Binding>>,
}

impl Default for ContactUniform {
    fn default() -> Self { Self { values: [Vec4::ZERO; 37], binding: None } }
}

impl PartialEq for ContactUniform {
    fn eq(&self, other: &Self) -> bool {
        // 扩展材质持有同一缓冲，人物移动时不必复制基础材质或重选该实例的管线。
        match (&self.binding, &other.binding) {
            (Some(a), Some(b)) if Arc::ptr_eq(a, b) && a.buffer.get().is_some() => true,
            _ => self.values == other.values && self.buffer() == other.buffer(),
        }
    }
}

impl ContactUniform {
    fn buffer(&self) -> Option<&Handle<ShaderBuffer>> { self.binding.as_ref()?.buffer.get() }
}

impl Grass {
    fn key(&self) -> Key {
        [
            self.params, self.ground,
            #[cfg(feature = "ground-weather")]
            self.snow,
            #[cfg(feature = "ground-weather")]
            self.roof_grid,
        ].map(|v| v.to_array().map(f32::to_bits))
    }

    fn rows(&self) -> [Vec4; ROWS] {
        let mut rows = [Vec4::ZERO; ROWS];
        rows[0] = self.params;
        rows[1] = self.ground;
        rows[2..39].copy_from_slice(&self.contacts.values);
        #[cfg(feature = "ground-weather")]
        { rows[39] = self.snow; rows[40] = self.roof_grid; }
        rows
    }

    // 天气或屋顶也可能在接触更新之后改变，此时本帧仍按最新的完整参数构建。
    fn binding(&self) -> Option<&Binding> {
        self.contacts.binding.as_deref().filter(|b| b.key == self.key())
    }
}

#[derive(Default)]
pub(super) struct Uniforms {
    groups: Vec<Weak<Binding>>,
    changed: Vec<AssetId<Grass>>,
}

impl Uniforms {
    pub(super) fn update(&mut self, grass: &mut Assets<Grass>, values: [Vec4; 37]) {
        self.groups.retain(|w| w.strong_count() != 0);
        self.changed.extend(grass.iter().filter_map(|(id, g)| {
            (g.contacts.values != values || g.binding().is_none()).then_some(id)
        }));
        for id in self.changed.drain(..) {
            let current = grass.get(id).unwrap();
            if current.binding().is_some_and(|b| b.buffer.get().is_some()) {
                // PostUpdate 只修改 ShaderBuffer，不触发 MeshMaterial3d 的资产变更。
                grass.get_mut_untracked(id).unwrap().contacts.values = values;
                continue;
            }
            let key = current.key();
            let binding = self.groups.iter().filter_map(Weak::upgrade).find(|b| b.key == key)
                .unwrap_or_else(|| {
                    let b = Arc::new(Binding { key, buffer: OnceLock::new() });
                    self.groups.push(Arc::downgrade(&b));
                    b
                });
            // 首次建立绑定或独立使用 MaterialPlugin 时，正常发出材质事件。
            grass.get_mut(id).unwrap().contacts = ContactUniform { values, binding: Some(binding) };
        }
    }
}

pub(crate) fn upload_contacts(
    grass: Option<Res<Assets<Grass>>>,
    buffers: Option<ResMut<Assets<ShaderBuffer>>>,
) {
    let (Some(grass), Some(mut buffers)) = (grass, buffers) else { return };
    if !grass.is_changed() { return; }
    for (_, material) in grass.iter() {
        let Some(binding) = material.binding() else { continue };
        let handle = binding.buffer.get_or_init(|| {
            let mut buffer = ShaderBuffer::new(material.rows().to_vec(), RenderAssetUsages::default());
            buffer.buffer_usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
            buffers.add(buffer)
        });
        let mut buffer = buffers.get_mut(handle).expect("植被绑定的参数缓冲已被移除");
        if buffer.cast_slice::<Vec4>().unwrap()[2..39] != material.contacts.values {
            buffer.cast_slice_mut::<Vec4>().unwrap()[2..39].copy_from_slice(&material.contacts.values);
        }
    }
}

// 贴图、采样器与缺省贴图继续由 Bevy 按原声明生成。参数缓冲保持原完整布局。
#[derive(AsBindGroup)]
struct Images {
    #[texture(0)]
    #[sampler(1)]
    diffuse: Handle<Image>,
    #[texture(2)]
    #[sampler(3)]
    light: Handle<Image>,
    #[texture(8)]
    coverage: Option<Handle<Image>>,
    #[cfg(feature = "ground-weather")]
    #[texture(12)]
    #[sampler(13)]
    snow_mask: Option<Handle<Image>>,
    #[cfg(feature = "ground-weather")]
    #[texture(14)]
    roof: Option<Handle<Image>>,
}

impl AsBindGroup for Grass {
    type Data = PlantKey;
    type Param = (SRes<RenderAssets<GpuImage>>, SRes<FallbackImage>, SRes<RenderAssets<GpuShaderBuffer>>);

    fn label() -> &'static str { "Grass" }
    fn bind_group_data(&self) -> PlantKey { self.into() }

    fn bind_group_layout_entries(device: &RenderDevice, force: bool) -> Vec<BindGroupLayoutEntry> {
        let mut layout = Images::bind_group_layout_entries(device, force);
        layout.push(BindGroupLayoutEntry {
            binding: 4,
            visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE,
            ty: BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: Some(<[Vec4; ROWS]>::min_size()),
            },
            count: None,
        });
        layout
    }

    fn build_bind_group(
        &self, layout: &BindGroupLayout, device: &RenderDevice,
        param: &mut SystemParamItem<'_, '_, Self::Param>, force: bool, out: &mut BindGroupBuilder,
    ) -> Result<(), AsBindGroupError> {
        Images {
            diffuse: self.diffuse.clone(),
            light: self.light.clone(),
            coverage: self.coverage.clone(),
            #[cfg(feature = "ground-weather")]
            snow_mask: self.snow_mask.clone(),
            #[cfg(feature = "ground-weather")]
            roof: self.roof.clone(),
        }.build_bind_group(layout, device, param, force, out)?;
        let uniform = if let Some(handle) = self.binding().and_then(|b| b.buffer.get()) {
            // 与 Bevy 的 ShaderBuffer 绑定一样在 PrepareBindGroups 解析句柄。
            // PrepareAssets 内部两种资产无固定先后，此处提前查 GPU 会丢掉首帧。
            UnpreparedBindingResource::ShaderBuffer(handle.clone())
        } else {
            let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
            bytes.write(&self.rows()).unwrap();
            UnpreparedBindingResource::Buffer(device.create_buffer_with_data(&BufferInitDescriptor {
                label: None, usage: BufferUsages::UNIFORM, contents: bytes.as_ref(),
            }))
        };
        out.binding_resources.push((4, uniform));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{app::TaskPoolPlugin, asset::{AssetApp, AssetPlugin}, ecs::message::Messages};

    #[test]
    fn grass_binding_4_bytes() {
        let mut g = Grass::crown(default(), default(), None, -1., 0.38);
        g.params = Vec4::X;
        g.ground = Vec4::Y;
        g.contacts.values = std::array::from_fn(|i| Vec4::splat((i + 1) as f32));
        #[cfg(feature = "ground-weather")]
        { g.snow = Vec4::Z; g.roof_grid = Vec4::W; }
        let mut bytes = encase::UniformBuffer::new(Vec::<u8>::new());
        bytes.write(&g.rows()).unwrap();
        let expected: Vec<_> = [Vec4::X, Vec4::Y].into_iter().chain(g.contacts.values)
            .chain([Vec4::Z, Vec4::W]).take(ROWS).flat_map(|v| v.to_array()).flat_map(f32::to_le_bytes).collect();
        assert_eq!(bytes.into_inner(), expected);
        assert_eq!(<[Vec4; ROWS]>::min_size().get(), expected.len() as u64);
    }

    #[test]
    fn motion_updates_only_the_shared_buffer() {
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default(), crate::shaders::TerrainShaderPlugin))
            .init_asset::<Grass>()
            .init_asset::<ShaderBuffer>();
        let crown = |cutoff| Grass::crown(default(), default(), None, -1., cutoff);
        let mut uniforms = Uniforms::default();
        let mut grass = app.world_mut().resource_mut::<Assets<Grass>>();
        let a = grass.add(crown(0.5));
        let b = grass.add(crown(0.5).with_coverage(default()));
        let c = grass.add(crown(f32::from_bits(0.5f32.to_bits() + 1)));
        uniforms.update(&mut grass, [Vec4::X; 37]);
        // 实例材质可以在 PostUpdate 上传系统之前复制出基础材质。
        let instance_base = grass.get(&a).unwrap().clone();
        app.update();
        let handle = instance_base.contacts.buffer().unwrap();
        let grass = app.world().resource::<Assets<Grass>>();
        assert_eq!(grass.get(&b).unwrap().contacts.buffer(), Some(handle));
        assert_ne!(grass.get(&c).unwrap().contacts.buffer(), Some(handle));
        assert_eq!(app.world().resource::<Assets<ShaderBuffer>>().len(), 2);
        let mut changes = app.world().resource::<Messages<AssetEvent<Grass>>>().get_cursor_current();
        let mut uploads = app.world().resource::<Messages<AssetEvent<ShaderBuffer>>>().get_cursor_current();
        uniforms.update(&mut app.world_mut().resource_mut::<Assets<Grass>>(), [Vec4::Y; 37]);
        app.update();
        let world = app.world();
        assert_eq!(changes.read(world.resource()).count(), 0);
        assert_eq!(uploads.read(world.resource()).count(), 2);
        assert_eq!(&instance_base, world.resource::<Assets<Grass>>().get(&a).unwrap());
        let gpu = world.resource::<Assets<ShaderBuffer>>().get(handle).unwrap();
        assert_eq!(gpu.buffer_usage, BufferUsages::UNIFORM | BufferUsages::COPY_DST);
        assert_eq!(gpu.cast_slice::<Vec4>().unwrap(), &world.resource::<Assets<Grass>>().get(&a).unwrap().rows());
        uniforms.update(&mut app.world_mut().resource_mut::<Assets<Grass>>(), [Vec4::Y; 37]);
        app.update();
        assert_eq!(uploads.read(app.world().resource()).count(), 0);
        assert_eq!(changes.read(app.world().resource()).count(), 0);
    }

    #[cfg(feature = "ground-weather")]
    #[test]
    fn changing_weather_splits_and_rejoins_the_correct_group() {
        let mut app = App::new();
        app.init_resource::<Assets<Grass>>().init_resource::<Assets<ShaderBuffer>>()
            .add_systems(PostUpdate, upload_contacts);
        let mut uniforms = Uniforms::default();
        let mut grass = app.world_mut().resource_mut::<Assets<Grass>>();
        let crown = Grass::crown(default(), default(), None, -1., 0.38);
        let a = grass.add(crown.clone());
        let b = grass.add(crown);
        uniforms.update(&mut grass, [Vec4::X; 37]);
        app.update();
        let mut grass = app.world_mut().resource_mut::<Assets<Grass>>();
        grass.get_mut(&b).unwrap().roof_grid = Vec4::Y;
        assert!(grass.get(&b).unwrap().binding().is_none());
        uniforms.update(&mut grass, [Vec4::X; 37]);
        app.update();
        let grass = app.world().resource::<Assets<Grass>>();
        let first = grass.get(&a).unwrap().contacts.buffer().unwrap().clone();
        let changed = grass.get(&b).unwrap().contacts.buffer().unwrap();
        assert_ne!(&first, changed);
        let buffers = app.world().resource::<Assets<ShaderBuffer>>();
        assert_eq!(buffers.get(changed).unwrap().cast_slice::<Vec4>().unwrap()[40], Vec4::Y);
        let mut grass = app.world_mut().resource_mut::<Assets<Grass>>();
        grass.get_mut(&b).unwrap().roof_grid = Vec4::ZERO;
        uniforms.update(&mut grass, [Vec4::Y; 37]);
        assert_eq!(grass.get(&b).unwrap().contacts.buffer(), Some(&first));
    }

    #[test]
    fn standalone_grass_keeps_contact_updates_without_shader_plugin() {
        let mut grass = Assets::default();
        let plant = grass.add(Grass::crown(default(), default(), None, -1., 0.38));
        let mut uniforms = Uniforms::default();
        uniforms.update(&mut grass, [Vec4::X; 37]);
        let old = grass.get(&plant).unwrap().clone();
        uniforms.update(&mut grass, [Vec4::Y; 37]);
        let new = grass.get(&plant).unwrap();
        assert_ne!(&old, new);
        assert!(new.contacts.buffer().is_none());
        assert_eq!(new.rows()[2..39], [Vec4::Y; 37]);
    }
}
