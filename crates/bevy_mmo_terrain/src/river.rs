//! 地图水系参数：场景清单里的水面材质与河床来源。
//!
//! 水系属于场景要素，渲染侧的倒影相机与水面材质在渲染 crate 里，这里只保留数据。
use bevy::prelude::*;
use serde::Deserialize;

/// 地图数据给出的水面材质参数。`texture` 由装配方按批次填入，其余字段来自转换结果。
#[derive(Clone, Component, Deserialize)]
pub struct River {
    /// 水面批次在场景清单里的贴图编号。
    #[serde(skip)]
    pub texture: u32,
    /// 法线贴图编号。
    pub normal: u32,
    /// 泡沫贴图编号。
    pub foam: u32,
    /// 原材质参数，第十项的 x 分量是水面位移。
    pub params: [[f32; 4]; 11],
}

impl River {
    /// 按场景清单里的贴图编号与原材质参数构造。
    pub fn new(texture: u32, normal: u32, foam: u32, params: [[f32; 4]; 11]) -> Self {
        Self { texture, normal, foam, params }
    }

    // 在场景装配时调整原材质的 _Displacement，使可见性判定和着色器使用同一数值。
    pub fn displacement_mut(&mut self) -> &mut f32 {
        &mut self.params[9][0]
    }
}
