//! 原生窗口与资源插件。
use bevy::app::PluginGroupBuilder;
use bevy::prelude::*;
use bevy::window::WindowResolution;

/// 原生应用：默认插件、给定的资源根与窗口，并注册非整块压缩贴图的逐级回读。
pub fn app(title: &str, assets: &str, size: (u32, u32)) -> App {
    let mut app = App::new();
    app.add_plugins(plugins(title, assets, size)).add_plugins(bevy_mmo_core::original_astc::OriginalAstc);
    app
}

/// 默认插件加上游戏侧的资源根与主窗口。资源根由游戏侧传入，引擎不内置任何资源目录。
pub fn plugins(title: &str, assets: &str, (width, height): (u32, u32)) -> PluginGroupBuilder {
    DefaultPlugins.set(AssetPlugin { file_path: assets.to_owned(), ..default() }).set(WindowPlugin {
        primary_window: Some(Window {
            title: title.to_owned(),
            resolution: WindowResolution::new(width, height).with_scale_factor_override(1.),
            ..default()
        }),
        ..default()
    })
}
