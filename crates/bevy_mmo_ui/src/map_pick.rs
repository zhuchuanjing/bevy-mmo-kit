//! XYGuiMap.State_Scene.WorldPositionToScreen 和 XYClientCommon.ClosedPositionFinder。
//! 以实际绘制后的屏幕像素取整，图标大小和绘制次序不参与命中。
pub struct MapClick {
    pub pixel: [i32; 2],
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub width: f32,
}

impl MapClick {
    pub fn inside(&self) -> bool {
        (0..2).all(|axis| {
            let v = self.pixel[axis] as f32;
            self.origin[axis] < v && v < self.origin[axis] + self.size[axis]
        })
    }

    pub fn closest<T>(&self, points: impl IntoIterator<Item = (T, f32, f32)>) -> Option<T> {
        let mut best = None;
        let mut distance = i32::MAX;
        for (target, x, z) in points {
            if !(0. ..=self.width).contains(&x) || !(0. ..=self.width).contains(&z) {
                continue;
            }
            let px = (x / self.width * self.size[0] + self.origin[0]) as i32;
            let py = ((1. - z / self.width) * self.size[1] + self.origin[1]) as i32;
            let (dx, dy) = (self.pixel[0] - px, self.pixel[1] - py);
            if !(-4..=4).contains(&dx) || !(-4..=4).contains(&dy) {
                continue;
            }
            let d = dx * dx + dy * dy;
            if d == 0 {
                return Some(target);
            }
            // 距离相同保留表中较早的项目。
            if d < distance {
                distance = d;
                best = Some(target);
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chenliu_academy_integer_centers_and_ties() {
        let npcs = [(-20004, 494.2531, 405.2851), (-20006, 494.2005, 407.7146)];
        let hit = |scale: f32, pixel| MapClick {
            pixel, origin: [380. * scale, 71. * scale], size: [520. * scale; 2], width: 800.,
        }.closest(npcs);
        assert_eq!(hit(1., [701, 311]), None);
        assert_eq!(hit(1., [701, 325]), Some(-20006));
        assert_eq!(hit(1., [701, 326]), Some(-20004));
        assert_eq!(hit(1., [701, 327]), Some(-20004));
        assert_eq!(hit(1., [705, 331]), Some(-20004));
        assert_eq!(hit(1., [706, 327]), None);
        assert_eq!(hit(1.25, [876, 407]), Some(-20006));
        assert_eq!(hit(2., [1402, 655]), Some(-20004));
    }

    #[test]
    fn scene_edges_and_outside_world_do_not_pick() {
        let mut click = MapClick { pixel: [0, 90], origin: [0., 0.], size: [90.; 2], width: 900. };
        assert!(!click.inside());
        click.pixel = [1, 89];
        assert!(click.inside());
        assert_eq!(click.closest([(1, -1., 0.), (2, 0., -1.), (3, 0., 0.)]), Some(3));
        assert_eq!(click.closest([(1, 10., 10.), (2, 10., 10.)]), Some(1));
    }
}
