use bevy::{
    image::{ImageAddressMode, ImageArrayLayout, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{renderer::RenderDevice, settings::WgpuFeatures},
};
use bevy_mmo_kit::{
    grass::{self, Grass},
    micro,
    roof::RoofBuilder,
    scene::{self, Coverage, Mode, Stage, TerrainMaterial},
    scene_pack,
    surface::Surface,
    terrain, texture,
};
use serde::Deserialize;
use std::path::PathBuf;

const GRID: [usize; 2] = [513; 2];
const SIZE: Vec2 = Vec2::splat(900.);
const STEP: f32 = 900. / 512.;

#[derive(Resource)]
pub struct Village {
    path: PathBuf,
    format: &'static str,
    pub heights: Vec<f32>,
}

impl Village {
    pub fn read(&self, file: &str) -> Vec<u8> {
        std::fs::read(self.path.join(file)).unwrap_or_else(|e| panic!("卧龙村资源 {file} 读取失败 {e}"))
    }

    pub fn art(&self, name: &str) -> String {
        format!("{}/{}.ktx2", self.format, name.trim_end_matches(".png"))
    }

    pub fn color(&self, images: &mut Assets<Image>, name: &str, layers: u32) -> Handle<Image> {
        let path = self.art(name);
        let bytes = self.read(&path);
        images.add(texture::astc(&path, &bytes, layers, if layers > 1 { 8 } else { 4 }).unwrap())
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        terrain::height(&self.heights, GRID, Vec2::new(x, -z) / STEP)
    }

    pub fn field(&self) -> bevy_mmo_kit::water::HeightField<'_> {
        bevy_mmo_kit::water::HeightField { heights: &self.heights, grid: GRID, min: Vec2::ZERO, step: Vec2::splat(STEP) }
    }
}

#[derive(Resource)]
pub struct AssetRoot(pub PathBuf);

pub fn load(mut commands: Commands, root: Res<AssetRoot>, device: Res<RenderDevice>) {
    let features = device.features();
    let astc = features.contains(WgpuFeatures::TEXTURE_COMPRESSION_ASTC);
    let bc7 = features.contains(WgpuFeatures::TEXTURE_COMPRESSION_BC);
    let format = match std::env::var("WOLONG_TEXTURE").ok().as_deref() {
        None | Some("astc") if astc => "astc",
        None | Some("bc7") if bc7 => "bc7",
        request => panic!("无法加载纹理 {request:?}，显卡 ASTC={astc} BC7={bc7}"),
    };
    let village = Village::from_assets(root.0.clone(), format);
    commands.insert_resource(crate::route::Walk::load(&village));
    commands.insert_resource(village);
}

pub fn linear(server: &AssetServer, file: &str) -> Handle<Image> {
    server
        .load_builder()
        .with_settings(|s: &mut ImageLoaderSettings| {
            s.is_srgb = false;
        })
        .load(file.to_owned())
}

pub fn model_texture(server: &AssetServer, file: String, srgb: bool) -> Handle<Image> {
    server
        .load_builder()
        .with_settings(move |s: &mut ImageLoaderSettings| {
            s.is_srgb = srgb;
            s.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                anisotropy_clamp: 4,
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load(file)
}

struct Textures<'a>(&'a Village, &'a mut Assets<Image>, RoofBuilder);

impl scene::Sources for Textures<'_> {
    fn static_mesh(&mut self, batch: &scene::Batch, mesh: &Mesh) {
        // 与经典版卧龙村同一批屋顶。合批和切换 LOD 前按原始三角形建立半米格。
        if matches!(batch.texture, 641 | 647 | 667 | 708 | 714 | 716 | 719 | 721 | 725 | 753 | 769 | 770 | 790 | 791 | 801 | 802 | 814 | 826 | 835 | 840 | 848 | 858 | 874 | 880) {
            self.2.add_mesh(mesh);
        }
    }

    fn texture(&mut self, stage: Stage, id: u32, _: Option<f32>) -> Handle<Image> {
        let name = match stage {
            Stage::Prop => id.to_string(),
            Stage::Grass => format!("grass-{id}"),
        };
        self.0.color(self.1, &name, 1)
    }

    fn coverage(&mut self, _: Stage, kind: Coverage, _: u32, diffuse: &Handle<Image>) -> Option<Handle<Image>> {
        if matches!(kind, Coverage::None) {
            return None;
        }
        let mask = "canopy-alpha.bin";
        let image = grass::coverage_image(mask, self.1.get(diffuse).unwrap(), self.0.read(mask)).unwrap();
        Some(self.1.add(image))
    }
}

#[derive(Deserialize)]
struct Map {
    batches: Vec<scene_pack::Batch>,
    scales: Vec<f32>,
}

#[derive(Deserialize)]
struct Meadows {
    wind: [f32; 3],
    batches: Vec<Patch>,
}

#[derive(Deserialize)]
struct Patch {
    texture: u32,
    count: usize,
    mode: Option<u32>,
}

// 卧龙村按叶片、花枝和树干区分风动与透光。榕树预通道使用逐级透明度。
fn classify(b: scene_pack::Batch) -> (scene::Batch, scene::Look) {
    let id = b.texture;
    let mode = match b.mode.as_str() {
        "opaque" => Mode::Opaque,
        "mask" => Mode::Mask,
        "waterfall" => Mode::Waterfall,
        "water" => Mode::Water,
        "blend" => Mode::Blend,
        other => panic!("map.json 贴图 {id} 的批次类型 {other} 未知"),
    };
    let lighting = match id {
        _ if matches!(b.shader.as_deref(), Some("nature_windy_leaves_166" | "TreeSoftOcclusionLeaves")) => -1.,
        // 889 绿叶、806 花丛和 688 草叶均为大面积透明面片。
        838 | 730 | 767 | 889 | 806 | 688 => -2.,
        891 | 881 | 811 | 679 | 771 | 888 | 901 => -1.,
        902 | 762 => -3.,
        _ => 0.,
    };
    let solid = matches!(id, 658 | 677 | 680 | 748 | 788 | 792 | 794 | 807 | 825 | 833 | 857);
    let coverage = if id == 891 && mode == Mode::Mask { Coverage::Canopy } else { Coverage::None };
    (
        scene::Batch { texture: id, mode, vertices: b.vertices, indices: b.indices, cutoff: b.cutoff, water: b.water, gate: b.gate, moving_gate: b.moving_gate },
        scene::Look { lighting, solid, coverage },
    )
}

pub fn spawn(
    mut commands: Commands,
    village: Res<Village>,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut land: ResMut<Assets<TerrainMaterial>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut grass: ResMut<Assets<Grass>>,
) {
    let map: Map = serde_json::from_slice(&village.read("map.json")).unwrap();
    let meadow: Meadows = serde_json::from_slice(&village.read("grass.json")).unwrap();
    let micro = micro::bake(&mut images);
    let lightmap = linear(&server, "land_light.png");
    let material = TerrainMaterial::new(scene::Ground {
        diffuse: village.color(&mut images, "ground", map.scales.len() as u32),
        weights: server
            .load_builder()
            .with_settings(|s: &mut ImageLoaderSettings| {
                s.is_srgb = false;
                s.array_layout = Some(ImageArrayLayout::RowCount { rows: 3 });
            })
            .load("weights.png"),
        lightmap: lightmap.clone(),
        micro: micro.clone(),
        scales: map.scales,
        scales_y: None,
        player: Vec4::new(-1e6, -1e6, 1., 0.),
    });
    scene::spawn_terrain(&mut commands, &mut meshes, &mut land, material, &village.heights, GRID, Vec2::ZERO, SIZE);
    let batches: Vec<_> = map.batches.into_iter().map(classify).collect();
    let mut textures = Textures(&village, &mut images, RoofBuilder::new(Vec2::new(0., -SIZE.y), SIZE, 0.5));
    scene::spawn_props_with_batching(
        &mut commands,
        &mut meshes,
        &mut surfaces,
        &mut grass,
        scene::Props { name: "wolong", batches: &batches, bytes: &village.read("scenery.bin"), light: linear(&server, "prop_light.png"), micro },
        &mut textures,
        !cfg!(target_os = "macos"),
    );
    let patches: Vec<_> = meadow.batches.into_iter().map(|p| scene::GrassPatch { texture: p.texture, count: p.count, billboard: p.mode == Some(0) }).collect();
    scene::spawn_grass(
        &mut commands,
        &mut meshes,
        &mut grass,
        &patches,
        &village.read("grass.bin"),
        Vec2::ZERO,
        SIZE,
        meadow.wind,
        115.,
        0.38,
        lightmap,
        |p| match (p.billboard, p.texture) {
            (true, _) => grass::Shape::Billboard,
            (_, 842) => grass::Shape::Tuft,
            _ => grass::Shape::Cross,
        },
        |_| Coverage::None,
        &mut textures,
        |p| village.height(p.x, p.z),
    );
    let roof = textures.2.finish(&mut images);
    assert!(roof.image.is_some(), "卧龙村缺少屋顶遮挡");
    commands.insert_resource(roof);
    info!("地物 {} 批，草木 {} 簇", batches.len(), patches.iter().map(|p| p.count).sum::<usize>());
}

impl Village {
    pub fn from_assets(path: PathBuf, format: &'static str) -> Self {
        let mut village = Village { path, format, heights: Vec::new() };
        let data = village.read("height.bin");
        assert_eq!(data.len(), GRID[0] * GRID[1] * 4, "height.bin 高度网格错误");
        village.heights = data.chunks_exact(4).map(|v| f32::from_le_bytes(v.try_into().unwrap())).collect();
        info!("卧龙村 {format}，高度网格 {}", village.heights.len());
        village
    }
}

#[cfg(test)]
pub fn test_sight(village: &Village) -> scene::Sight {
    let map: Map = serde_json::from_slice(&village.read("map.json")).unwrap();
    let raw = village.read("scenery.bin");
    let mut bytes = raw.as_slice();
    let mut sight = scene::Sight::default();
    for (b, look) in map.batches.into_iter().map(classify) {
        let mesh = bevy_mmo_kit::scenery::mesh(&mut bytes, b.vertices, b.indices).unwrap();
        sight.include(&mesh, &b, &look);
    }
    sight.finish();
    sight
}
