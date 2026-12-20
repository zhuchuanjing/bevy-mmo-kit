use super::village::{Village, linear};
use bevy::{camera::RenderTarget, diagnostic::FrameCount, prelude::*, render::storage::ShaderBuffer};
use bevy_mmo_kit::{
    view::MainCamera,
    water::{self, Mirror, River, Water},
};

struct Maps<'a>(&'a Village);

impl water::Textures for Maps<'_> {
    fn surface(&mut self, images: &mut Assets<Image>, file: &str) -> Handle<Image> {
        self.0.color(images, file, 1)
    }
    fn linear(&self, server: &AssetServer, file: &str) -> Handle<Image> {
        linear(server, file)
    }
    fn art(&self, server: &AssetServer, file: &str) -> Handle<Image> {
        server.load(self.0.art(file))
    }
}

pub fn prepare(
    mut commands: Commands,
    village: Res<Village>,
    server: Res<AssetServer>,
    rivers: Query<(Entity, &River, &Mesh3d)>,
    camera: Single<(Entity, &Camera, &DistanceFog), With<MainCamera>>,
    window: Single<&Window>,
    meshes: Res<Assets<Mesh>>,
    mut materials: ResMut<Assets<Water>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut images: ResMut<Assets<Image>>,
) {
    let (entity, view, fog) = camera.into_inner();
    water::prepare(
        &mut commands,
        &rivers,
        water::MainView { entity, sky: None, fog: Some(fog), clear_color: view.clear_color.clone(), size: window.physical_size() },
        &server,
        &meshes,
        &mut materials,
        &mut buffers,
        &mut images,
        water::Scene { prefix: "wolong", min: Vec2::ZERO, size: Vec2::splat(900.), scene_layout: false, bed: water::Bed::Texture },
        &mut Maps(&village),
        bevy_mmo_kit::scene::Landscape,
    );
}

pub fn update(
    village: Res<Village>,
    camera: Single<(Ref<Transform>, Ref<Projection>), (With<MainCamera>, Without<Mirror>)>,
    window: Single<&Window>,
    mut mirrors: Query<(&mut Mirror, &mut Camera, &mut RenderTarget, &mut Projection, &mut Transform), With<Mirror>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<Water>>,
    samples: Option<Single<&water::WaterSamples>>,
    frame: Res<FrameCount>,
    time: Res<Time>,
    mut state: ResMut<water::State>,
) {
    let (eye, lens) = camera.into_inner();
    water::sync(
        &mut state,
        &mut mirrors,
        &mut images,
        &mut materials,
        samples.map(Single::into_inner),
        water::SyncView {
            eye: &eye,
            lens: &lens,
            size: window.physical_size(),
            changed: eye.is_changed() || lens.is_changed(),
            settings_changed: false,
            enabled: true,
            field: Some(village.field()),
            wader: None,
            time: &time,
            frame: frame.0,
        },
    );
}
