//! 地表分块与批次开关。
//!
//! 私有引擎里这两项和 macOS 的渲染批次优化写在一起，那部分依赖 Bevy 内部接口，
//! 公开版本只保留可移植的分块开关。

/// 是否把地表分块加倍。macOS 上部分设备的合批预取会拖慢小块提交，可以用环境变量打开。
pub fn terrain_enabled() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::env::var("BEVY_MMO_TERRAIN_BATCH").as_deref() == Ok("1")
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
