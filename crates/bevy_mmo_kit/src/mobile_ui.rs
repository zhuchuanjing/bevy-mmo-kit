//! 移动界面的密度适配。独立于渲染后端、场景画质和动态分辨率。

/// 在原布局的等比适配之后，给手机上的文字和对应操作区增加可读尺寸。
///
/// `display_px` 是宿主窗口的实际像素，不能传动态缩小的 3D 渲染尺寸。
/// `pixels_per_point` 是同一窗口每逻辑像素的设备像素数（网页为 DPR）。
/// 横竖屏使用同一短边，安全区和窗口可容纳的最大尺寸留给各布局处理。
pub fn scale(display_px: [u32; 2], pixels_per_point: f32, mobile: bool) -> f32 {
    let short = display_px[0].min(display_px[1]);
    if !mobile || short == 0 || !pixels_per_point.is_finite() || pixels_per_point <= 0. {
        return 1.;
    }
    // 布局已随屏幕缩放。平方根补偿短边不足，避免在小屏上挤掉交互区域。
    let logical = short as f32 / pixels_per_point;
    (1000. / logical).sqrt().clamp(1., 1.7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equivalent_displays_and_rotation() {
        let phone = scale([1792, 828], 2., true);
        assert!((1.55..1.56).contains(&phone));
        assert_eq!(phone, scale([1242, 2688], 3., true));
        assert_eq!(phone, scale([896, 414], 1., true));
        assert!(scale([1792, 828], 1., true) < phone);
        assert!(scale([2048, 1536], 2., true) < phone);
        assert_eq!(scale([800, 480], 2., true), 1.7);
    }

    #[test]
    fn desktop_and_unavailable_metrics() {
        assert_eq!(scale([1792, 828], 2., false), 1.);
        assert_eq!(scale([0, 828], 2., true), 1.);
        assert_eq!(scale([2300, 2100], 2., true), 1.);
        for ratio in [0., -1., f32::NAN, f32::INFINITY] {
            assert_eq!(scale([1792, 828], ratio, true), 1.);
        }
    }
}
