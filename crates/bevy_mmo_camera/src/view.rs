//! 视图标记：引擎的相机、景深和环境系统按这些标记找到主相机和被跟随的角色。
use bevy::prelude::*;

/// 渲染场景的主相机。
#[derive(Component)]
pub struct MainCamera;

/// 景深对焦跟随的角色。`height` 是注视点相对角色位置的高度。
#[derive(Component)]
pub struct FocusTarget {
    pub height: f32,
}
