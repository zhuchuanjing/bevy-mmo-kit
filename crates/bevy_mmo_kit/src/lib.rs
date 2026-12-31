//! 通用插件、资源及各模块的统一入口。

#[cfg(not(target_arch = "wasm32"))]
pub mod desktop;
pub mod lod;
pub mod mobile_ui;
pub mod canvas_font;
pub mod manifest;
pub mod trail;
pub mod ambience;
pub use bevy_mmo_audio::{audio, audio_play, audio_scene};
pub use bevy_mmo_avatar::{assembly, gait, locomotion, motion, peer_motion, pose, role_preview, role_sphere, skin, toon};
pub use bevy_mmo_camera::{camera, camera_probe, view};
pub use bevy_mmo_core::{curve, original_astc, runtime_table, texture};
pub use bevy_mmo_fx::{fountain, particle, particle_alpha, prefab, prefab_glass, prefab_glow, prefab_particles, sprite_emitter};
pub use bevy_mmo_nav::{ground, nav_route};
pub use bevy_mmo_net::{exchange, wire};
#[cfg(not(target_arch = "wasm32"))]
pub use bevy_mmo_net::{native, platform, site};
#[cfg(target_arch = "wasm32")]
pub use bevy_mmo_net::web_page;
pub use bevy_mmo_environment::{area_fog, environment, roof, sky_fog, world_environment};
pub use bevy_mmo_environment::shaders::SnowMask;
pub use bevy_mmo_render::{benchmark, opaque_depth, post, post_fog, post_ssao, water, WEBGL2};
#[cfg(not(target_arch = "wasm32"))]
pub use bevy_mmo_render::capture;
pub use bevy_mmo_terrain::{collision, gate_anim, gate_frames, grass, grid, height_field, layers, micro, river, scene, scene_pack, scenery, surface, terrain};
pub use bevy_mmo_ui::{map_pick, ui, ui_image, ui_skin, ui_xml};
pub use bevy_mmo_ui::ui::TextInputFocusPlugin;
#[cfg(target_arch = "wasm32")]
pub use bevy_mmo_ui::text_input;
mod shader_assets;
pub use shader_assets::EngineShaders;
