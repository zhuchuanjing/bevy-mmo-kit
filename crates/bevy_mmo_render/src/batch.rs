//! 渲染批次开关。
//!
//! 私有引擎里这一项和 macOS 的渲染批次优化写在一起，那部分依赖 Bevy 内部接口，
//! 公开版本只保留接口形状，调用方自己决定是否实现。

/// 是否在绘制等待期间做额外准备。公开版本恒为否。
pub fn drawable_enabled() -> bool {
    false
}

/// 绘制等待期间的额外准备。公开版本是空实现。
pub fn prepare_during_drawable_wait(_app: &mut bevy::app::App) {}
