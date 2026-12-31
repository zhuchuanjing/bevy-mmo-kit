//! Atlas slicing, tinting, XML layout interpretation, skins and browser text input.
//!
//! 场景资源和玩法规则由接入方提供。

pub mod ui;
pub mod ui_xml;
pub mod ui_image;
pub mod ui_skin;
#[cfg(target_arch = "wasm32")]
pub mod text_input;
pub mod map_pick;
pub mod shaders;
