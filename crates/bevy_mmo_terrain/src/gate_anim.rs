//! 机关门的位移动画：开门与关门各一条关键帧曲线，状态值 0 关、1 开、3 停播。
//!
//! 门的网格顶点已在场景坐标内，动画只改变相对位移。状态来源由游戏侧给出。
use bevy_mmo_core::curve::{Key, sample};
use bevy::prelude::*;
use serde::Deserialize;

#[derive(Component, Clone, Deserialize)]
pub struct Gate {
    index: usize,
    open: Vec<Key<3>>,
    close: Vec<Key<3>>,
    #[serde(skip)]
    playing: Option<(bool, f32)>,
}

impl Gate {
    /// 门在副本里的序号。
    pub fn index(&self) -> usize {
        self.index
    }

    /// 是否正在播放开关动画。
    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }

    /// 按状态值摆放门。`entering` 为真时直接摆到终点，否则从起点开始播放。
    pub fn apply(&mut self, pose: &mut Transform, value: i32, entering: bool) {
        self.playing = None;
        if value == 3 {
            return;
        }
        let open = value == 1;
        let keys = if open { &self.open } else { &self.close };
        let time = if entering { keys.last().unwrap().0 } else { 0. };
        pose.translation = Vec3::from_array(sample(keys, time));
        if !entering {
            self.playing = Some((open, time));
        }
    }

    /// 推进开关动画，播完后停在终点。
    pub fn step(&mut self, pose: &mut Transform, dt: f32) {
        if let Some((open, elapsed)) = self.playing {
            let keys = if open { &self.open } else { &self.close };
            let time = elapsed + dt;
            pose.translation = Vec3::from_array(sample(keys, time));
            self.playing = (time < keys.last().unwrap().0).then_some((open, time));
        }
    }
}

/// 跟随碰撞机关当前姿态的可见门板，按物件编号取姿态。
#[derive(Component)]
pub struct MovingGate(pub i64);

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        // 关键帧依次是时间、值、入切线、出切线。
        serde_json::from_str(
            r#"{"index":2,
                "open":[[0.0,[0.0,0.0,0.0],[0.0,0.0,0.0],[0.0,0.0,0.0]],[1.0,[0.0,0.0,2.0],[0.0,0.0,0.0],[0.0,0.0,0.0]]],
                "close":[[0.0,[0.0,0.0,2.0],[0.0,0.0,0.0],[0.0,0.0,0.0]],[0.5,[0.0,0.0,0.0],[0.0,0.0,0.0],[0.0,0.0,0.0]]]}"#,
        )
        .unwrap()
    }

    #[test]
    fn enter_places_the_gate_at_the_end_of_its_state() {
        let mut gate = gate();
        assert_eq!(gate.index(), 2);
        let mut pose = Transform::IDENTITY;
        gate.apply(&mut pose, 1, true);
        assert_eq!(pose.translation, Vec3::new(0., 0., 2.));
        assert!(!gate.playing());
        gate.apply(&mut pose, 0, true);
        assert_eq!(pose.translation, Vec3::ZERO);
    }

    #[test]
    fn change_plays_from_the_start_and_stops_at_the_end() {
        let mut gate = gate();
        let mut pose = Transform::IDENTITY;
        gate.apply(&mut pose, 1, false);
        assert!(gate.playing());
        assert_eq!(pose.translation, Vec3::ZERO);
        gate.step(&mut pose, 0.5);
        assert_eq!(pose.translation, Vec3::new(0., 0., 1.));
        gate.step(&mut pose, 1.);
        assert_eq!(pose.translation, Vec3::new(0., 0., 2.));
        assert!(!gate.playing());
        // 状态 3 表示停播，门停在当前位置。
        gate.apply(&mut pose, 0, false);
        gate.step(&mut pose, 0.25);
        let stopped = pose.translation;
        gate.apply(&mut pose, 3, false);
        gate.step(&mut pose, 1.);
        assert_eq!(pose.translation, stopped);
        assert!(!gate.playing());
    }
}
