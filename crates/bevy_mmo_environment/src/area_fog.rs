//! 区域雾：按分区图每秒检查一次所在分区，三秒内从旧值过渡到新值。
//! 分区图与各分区的雾参数由游戏侧给出，写入引擎雾基线的时机由游戏侧决定。
use bevy::prelude::*;

#[derive(Resource)]
pub struct AreaFog {
    cells: Vec<u8>,
    zones: Vec<[f32; 5]>,
    area: Option<u8>,
    check: f32,
    blend: f32,
    initial: [f32; 5],
    from: [f32; 5],
    to: [f32; 5],
}

impl AreaFog {
    /// `cells` 是 256×256 的分区图，`zones` 按分区编号给出雾参数，`initial` 是进图时的取值。
    pub fn new(cells: Vec<u8>, zones: Vec<[f32; 5]>, initial: [f32; 5]) -> Result<Self, String> {
        if cells.len() != 256 * 256 {
            return Err(format!("分区图尺寸不符：{} 字节", cells.len()));
        }
        if let Some(id) = cells.iter().max()
            && (*id as usize) >= zones.len()
        {
            return Err(format!("分区 {id} 超出区域雾表长度 {}", zones.len()));
        }
        Ok(Self { cells, zones, area: None, check: 0., blend: 3., initial, from: initial, to: initial })
    }

    /// 进图时的取值。
    pub fn initial(&self) -> [f32; 5] {
        self.initial
    }

    /// 当前过渡值。
    pub fn current(&self) -> [f32; 5] {
        std::array::from_fn(|i| self.from[i].lerp(self.to[i], self.blend / 3.))
    }

    /// 每帧调用。分区变化的那一帧返回过渡起点，过渡期间返回当前值，其余时间返回 `None`。
    pub fn tick(&mut self, uv: Vec2, dt: f32) -> Option<[f32; 5]> {
        self.check += dt;
        if self.check > 1. && uv.min_element() >= 0. && uv.max_element() < 1. {
            self.check = 0.;
            let [x, z] = (uv * 256.).as_uvec2().to_array();
            let area = self.cells[(z * 256 + x) as usize];
            if self.area != Some(area) {
                self.area = Some(area);
                self.from = self.to;
                self.to = self.zones[area as usize];
                self.blend = 0.;
                return Some(self.from);
            }
        }
        if self.blend >= 3. {
            return None;
        }
        self.blend = (self.blend + dt).min(3.);
        Some(self.current())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_sizes_and_unknown_zones() {
        assert!(AreaFog::new(vec![0; 100], vec![[0.; 5]], [0.; 5]).is_err());
        assert!(AreaFog::new(vec![2; 256 * 256], vec![[0.; 5]], [0.; 5]).is_err());
        assert!(AreaFog::new(vec![0; 256 * 256], vec![[0.; 5]], [0.; 5]).is_ok());
    }

    #[test]
    fn checks_the_region_once_a_second_and_blends_for_three() {
        let initial = [0., 0., 0., 50., 250.];
        let normal = [0.6, 0.5, 0.4, 60., 200.];
        let forest = [0.3, 0.2, 0.5, 5., 100.];
        let mut cells = vec![0; 256 * 256];
        cells[64 * 256 + 192] = 1;
        let mut state = AreaFog::new(cells, vec![normal, forest], initial).unwrap();
        let city = Vec2::new(0.25, 0.75);
        let trees = Vec2::new(0.75, 0.25);
        assert_eq!(state.tick(city, 1.), None);
        assert_eq!(state.tick(city, 0.1), Some(initial));
        assert_eq!(state.tick(city, 3.), Some(normal));
        assert_eq!(state.tick(trees, 0.9), None);
        assert_eq!(state.tick(trees, 0.2), Some(normal));
        let half = state.tick(trees, 1.5).unwrap();
        assert_eq!(&half[3..], &[32.5, 150.]);
        assert_eq!(state.tick(trees, 1.5), Some(forest));
        assert_eq!(state.tick(trees, 0.1), None);
        assert_eq!(state.initial(), initial);
    }
}
