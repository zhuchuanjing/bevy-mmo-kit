//! Post processing, volumetric fog, SSAO, water reflection and offscreen capture.
//!
//! 场景资源和玩法规则由接入方提供。

pub mod post;
pub mod post_fog;
pub mod post_ssao;
pub mod water;
pub mod opaque_depth;
#[cfg(all(feature = "webgl-web", target_arch = "wasm32"))]
mod opaque_depth_gl;
#[cfg(target_os = "macos")]
pub mod mac_render_qos;
pub mod benchmark;
#[cfg(not(target_arch = "wasm32"))]
pub mod capture;
pub use bevy_mmo_camera::view;
pub mod shaders;
pub mod batch;
#[cfg(feature = "webgl-web")]
mod webgl_texture;

// 网页端是否使用 WebGL2 后端。WebGL2 走 GLSL 后端：对深度纹理的 textureLoad 无法翻译，
// 计算着色器与动态存储缓冲不可用，依赖这些能力的管线在 WebGL2 构建下关闭。
pub const WEBGL2: bool = cfg!(feature = "webgl-web");
