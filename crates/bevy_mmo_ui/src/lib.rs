//! Atlas slicing, tinting, XML layout interpretation, skins and browser text input.
//!
//! 本 crate 是将魂三国客户端引擎的可公开部分，独立于游戏玩法与美术资源。

pub mod ui;
pub mod ui_xml;
pub mod ui_image;
pub mod ui_skin;
#[cfg(target_arch = "wasm32")]
pub mod text_input;
pub mod map_pick;
pub mod shaders;
