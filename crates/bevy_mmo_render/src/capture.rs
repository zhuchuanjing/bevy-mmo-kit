//! 离屏截图目标与截图保存。截图时机与文件名由各游戏决定。
use crate::view::MainCamera;
use bevy::{
    prelude::*,
    render::{
        render_resource::{TextureFormat, TextureUsages},
        view::screenshot::{Screenshot, save_to_disk},
    },
};

/// 离屏截图目标：主相机改写到这个纹理，截图不依赖窗口。
#[derive(Resource)]
pub struct CaptureTarget(pub Handle<Image>);

pub fn setup_capture_target(mut commands: Commands, mut images: ResMut<Assets<Image>>, window: Single<&Window>) {
    let mut image = Image::new_target_texture(window.physical_width(), window.physical_height(), TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    commands.insert_resource(CaptureTarget(images.add(image)));
}

pub fn bind_capture_target(target: Res<CaptureTarget>, mut cameras: Query<&mut bevy::camera::RenderTarget, (With<MainCamera>, Added<Camera>)>) {
    for mut output in &mut cameras {
        *output = bevy::camera::RenderTarget::Image(target.0.clone().into());
    }
}

/// 保存一次截图：有离屏目标时截目标，否则截主窗口。目录不存在时先建。
pub fn save(commands: &mut Commands, target: Option<Handle<Image>>, path: impl Into<String>) {
    let path = path.into();
    if let Some(folder) = std::path::Path::new(&path).parent().filter(|folder| !folder.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).unwrap_or_else(|error| panic!("无法创建截图目录 {folder:?} {error}"));
    }
    let shot = target.map_or_else(Screenshot::primary_window, Screenshot::image);
    commands.spawn(shot).observe(save_to_disk(path));
}
