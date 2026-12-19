//! 动作采样：姿态混合、两段动作的交叉淡入、上身动作叠加下半身动作，
//! 以及站立与移动两个循环动作的交叉淡化状态机。
//! 动作表、状态选择与打断规则由游戏侧给出，引擎只提供采样、叠加与过渡。
use crate::skin::{Bone, Clip};
use bevy::prelude::*;

/// 按权重混合两个姿态。
pub fn blend(a: Transform, b: Transform, weight: f32) -> Transform {
    Transform {
        translation: a.translation.lerp(b.translation, weight),
        rotation: a.rotation.slerp(b.rotation, weight),
        scale: a.scale.lerp(b.scale, weight),
    }
}

/// 两段动作的交叉淡入：当前动作与上一段动作按权重过渡。
pub struct Crossfade<'a> {
    pub current: (&'a Clip, f32),
    pub previous: (&'a Clip, f32),
    pub weight: f32,
}

impl Crossfade<'_> {
    pub fn pose(&self, joint: usize, rest: &Bone) -> Transform {
        let pose = self.current.0.tracks[joint].pose(self.current.1, rest);
        if self.weight >= 1. {
            return pose;
        }
        blend(self.previous.0.tracks[joint].pose(self.previous.1, rest), pose, self.weight)
    }
}

/// 上身动作叠加下半身动作。下半身的轨道只覆盖有曲线的通道，
/// 没有曲线的通道保留上身的姿态。动作首尾各用 `fade` 秒与基础姿态过渡。
pub struct Layered<'a> {
    pub upper: &'a Clip,
    pub time: f32,
    pub lower: Option<(&'a Clip, f32)>,
    pub fade: f32,
}

impl Layered<'_> {
    pub fn pose(&self, joint: usize, rest: &Bone, base: Transform) -> Transform {
        let mut pose = self.upper.tracks[joint].pose(self.time, rest);
        if let Some((clip, clock)) = self.lower {
            let bone = Bone { parent: rest.parent, t: pose.translation, q: pose.rotation, s: pose.scale };
            pose = clip.tracks[joint].pose(clock, &bone);
        }
        let weight = (self.time.min(self.upper.duration - self.time) / self.fade).clamp(0., 1.);
        if weight == 0. {
            return base;
        }
        if weight == 1. {
            return pose;
        }
        blend(base, pose, weight)
    }
}

/// 权重变化速率：每秒变化量按 `dt * 值` 推进，过渡时长按 `dt / 值` 推进。
#[derive(Clone, Copy)]
pub enum Rate {
    PerSecond(f32),
    Duration(f32),
}

impl Rate {
    fn delta(self, dt: f32) -> f32 {
        match self {
            Rate::PerSecond(rate) => dt * rate,
            Rate::Duration(seconds) => dt / seconds,
        }
    }
}

/// 站立与移动循环动作交叉淡化的规则，数值与时序由游戏侧给出。
pub struct BlendRule {
    /// 进入移动与停下时的权重变化速率。
    pub rise: Rate,
    pub fall: Rate,
    /// 从静止起步且权重为 0 时把移动时钟归零；从移动到静止且权重为 1 时把站立时钟归零。
    pub reset_move: bool,
    pub reset_stand: bool,
}

/// 站立与移动的交叉淡化状态：权重、两段时钟与上一帧是否在移动。
#[derive(Default)]
pub struct Locomotion {
    pub weight: f32,
    pub stand_time: f32,
    pub move_time: f32,
    pub moving: bool,
}

impl Locomotion {
    /// 推进一帧：先按上一帧的移动状态与权重处理起步/停步归零，再更新权重与两个时钟。
    /// 站立时钟每帧推进 `dt`；移动时钟按 `move_rate` 倍率推进，没有移动动作时不推进。
    pub fn step(
        &mut self,
        dt: f32,
        moving: bool,
        stand_duration: f32,
        move_duration: Option<f32>,
        move_rate: f32,
        rule: &BlendRule,
    ) {
        if moving {
            if rule.reset_move && !self.moving && self.weight == 0. {
                self.move_time = 0.;
            }
            self.weight = (self.weight + rule.rise.delta(dt)).clamp(0., 1.);
        } else {
            if rule.reset_stand && self.moving && self.weight == 1. {
                self.stand_time = 0.;
            }
            self.weight = (self.weight - rule.fall.delta(dt)).clamp(0., 1.);
        }
        self.moving = moving;
        self.stand_time = (self.stand_time + dt) % stand_duration;
        if let Some(duration) = move_duration {
            self.move_time = (self.move_time + dt * move_rate) % duration;
        }
    }

    /// 三段选择姿态：权重为 0 只取站立，为 1 只取移动，中间按权重混合。
    /// 两端姿态按需采样，权重为 0 时不会采样移动动作。
    pub fn pose(&self, stand: impl FnOnce() -> Transform, moving: impl FnOnce() -> Transform) -> Transform {
        if self.weight == 0. {
            stand()
        } else if self.weight == 1. {
            moving()
        } else {
            blend(stand(), moving(), self.weight)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::Track;

    fn rest() -> Bone {
        Bone { parent: None, t: Vec3::ZERO, q: Quat::IDENTITY, s: Vec3::ONE }
    }

    // 一条只有平移曲线的轨道，整段保持在 (x, 0, 0)。
    fn clip(duration: f32, x: f32) -> Clip {
        Clip { duration, tracks: vec![Track { t: vec![[0., x, 0., 0.], [duration, x, 0., 0.]], q: vec![], s: vec![] }] }
    }

    #[test]
    fn blend_reaches_both_ends_and_the_middle() {
        let a = Transform::from_translation(Vec3::ZERO);
        let b = Transform::from_translation(Vec3::new(2., 0., 0.)).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        let start = blend(a, b, 0.);
        assert!(start.translation.abs_diff_eq(a.translation, 1e-6) && start.rotation.abs_diff_eq(a.rotation, 1e-6));
        let end = blend(a, b, 1.);
        assert!(end.translation.abs_diff_eq(b.translation, 1e-6) && end.rotation.abs_diff_eq(b.rotation, 1e-6));
        let middle = blend(a, b, 0.5);
        assert!(middle.translation.abs_diff_eq(Vec3::new(1., 0., 0.), 1e-6));
        assert!(middle.rotation.abs_diff_eq(Quat::from_rotation_y(std::f32::consts::FRAC_PI_4), 1e-6));
    }

    #[test]
    fn crossfade_starts_on_the_previous_clip() {
        let current = clip(1., 2.);
        let previous = clip(1., 0.);
        let sample = |weight| Crossfade { current: (&current, 0.5), previous: (&previous, 0.5), weight };
        assert!(sample(0.).pose(0, &rest()).translation.abs_diff_eq(Vec3::ZERO, 1e-6));
        assert!(sample(1.).pose(0, &rest()).translation.abs_diff_eq(Vec3::new(2., 0., 0.), 1e-6));
        assert!(sample(0.5).pose(0, &rest()).translation.abs_diff_eq(Vec3::new(1., 0., 0.), 1e-6));
    }

    #[test]
    fn layered_overlay_keeps_upper_channels_without_curves() {
        let upper = Clip { duration: 2., tracks: vec![Track { t: vec![[0., 0., 0., 0.], [2., 2., 0., 0.]], q: vec![[0., 0., 1., 0., 0.], [2., 0., 1., 0., 0.]], s: vec![] }] };
        let lower = clip(1., 0.).tracks.into_iter().map(|mut track| {
            track.t = vec![[0., 0., 5., 0.], [1., 0., 5., 0.]];
            track
        }).collect::<Vec<_>>();
        let lower = Clip { duration: 1., tracks: lower };
        let base = Transform::from_translation(Vec3::new(9., 9., 9.));
        let sample = |time| Layered { upper: &upper, time, lower: Some((&lower, 0.5)), fade: 0.1 };
        // 首尾落在基础姿态上。
        assert_eq!(sample(0.).pose(0, &rest(), base), base);
        assert_eq!(sample(2.).pose(0, &rest(), base), base);
        // 中段完全采用叠加后的姿态：平移来自下半身，旋转来自上半身。
        let pose = sample(1.).pose(0, &rest(), base);
        assert!(pose.translation.abs_diff_eq(Vec3::new(0., 5., 0.), 1e-6));
        assert!(pose.rotation.abs_diff_eq(Quat::from_rotation_y(std::f32::consts::PI), 1e-5));
        // 淡入区间内与基础姿态按权重过渡。
        let half = sample(0.05).pose(0, &rest(), base);
        assert!(half.translation.abs_diff_eq(Vec3::new(9., 9., 9.).lerp(Vec3::new(0., 5., 0.), 0.5), 1e-6));
    }

    #[test]
    fn gait_symmetric_ramp_and_clocks() {
        let rule = BlendRule {
            rise: Rate::PerSecond(7.),
            fall: Rate::PerSecond(7.),
            reset_move: false,
            reset_stand: false,
        };
        let mut gait = Locomotion { weight: 0., stand_time: 0.9, move_time: 1.5, moving: false };
        let dt = 0.125;
        // 对称 7/秒升降，两段时钟常走且不归零。
        gait.step(dt, true, 1., Some(2.), 2., &rule);
        assert_eq!(gait.weight, dt * 7.);
        assert_eq!(gait.stand_time, (0.9 + dt) % 1.);
        assert_eq!(gait.move_time, (1.5 + dt * 2.) % 2.);
        gait.step(dt, true, 1., Some(2.), 2., &rule);
        assert_eq!(gait.weight, 1.);
        gait.step(dt, false, 1., Some(2.), 2., &rule);
        assert_eq!(gait.weight, 1. - dt * 7.);
        gait.step(dt, false, 1., Some(2.), 2., &rule);
        assert_eq!(gait.weight, 0.);
        // 关闭归零规则时，起步与停步都不清对方时钟。
        let mut gait = Locomotion { weight: 0., stand_time: 0.5, move_time: 0.4, moving: false };
        gait.step(dt, true, 1., Some(2.), 1., &rule);
        assert_eq!(gait.move_time, 0.4 + dt);
        assert_eq!(gait.stand_time, 0.5 + dt);
        let mut gait = Locomotion { weight: 1., stand_time: 0.5, move_time: 0.4, moving: true };
        gait.step(dt, false, 1., Some(2.), 1., &rule);
        assert_eq!(gait.stand_time, 0.5 + dt);
        assert_eq!(gait.move_time, 0.4 + dt);
    }

    #[test]
    fn gait_duration_ramp_matches_015_up_and_02_down() {
        let rule = BlendRule {
            rise: Rate::Duration(0.15),
            fall: Rate::Duration(0.2),
            reset_move: true,
            reset_stand: true,
        };
        let mut gait = Locomotion::default();
        let dt = 0.015;
        gait.step(dt, true, 1., Some(1.), 1., &rule);
        assert_eq!(gait.weight, dt / 0.15);
        for _ in 0..10 {
            gait.step(dt, true, 1., Some(1.), 1., &rule);
        }
        assert_eq!(gait.weight, 1.);
        gait.step(dt, false, 1., Some(1.), 1., &rule);
        assert_eq!(gait.weight, 1. - dt / 0.2);
        for _ in 0..20 {
            gait.step(dt, false, 1., Some(1.), 1., &rule);
        }
        assert_eq!(gait.weight, 0.);
    }

    #[test]
    fn gait_resets_clocks_on_start_and_stop_when_configured() {
        let rule = BlendRule {
            rise: Rate::Duration(0.15),
            fall: Rate::Duration(0.2),
            reset_move: true,
            reset_stand: true,
        };
        let dt = 0.1;
        let mut gait = Locomotion { weight: 0., stand_time: 0.5, move_time: 0.4, moving: false };
        gait.step(dt, true, 1., Some(2.), 1., &rule);
        assert_eq!(gait.move_time, dt);
        assert_eq!(gait.stand_time, 0.5 + dt);
        assert!(gait.moving);
        // 权重尚未到 0 时起步不归零移动时钟。
        let mut gait = Locomotion { weight: 0.5, stand_time: 0.5, move_time: 0.4, moving: false };
        gait.step(dt, true, 1., Some(2.), 1., &rule);
        assert_eq!(gait.move_time, 0.4 + dt);
        // 权重到 1 时停步把站立时钟归零，移动时钟仍继续推进。
        let mut gait = Locomotion { weight: 1., stand_time: 0.5, move_time: 0.4, moving: true };
        gait.step(dt, false, 1., Some(2.), 1., &rule);
        assert_eq!(gait.stand_time, dt);
        assert_eq!(gait.move_time, 0.4 + dt);
        assert_eq!(gait.weight, 1. - dt / 0.2);
        assert!(!gait.moving);
        // 权重尚未到 1 时停步不归零站立时钟。
        let mut gait = Locomotion { weight: 0.5, stand_time: 0.5, move_time: 0.4, moving: true };
        gait.step(dt, false, 1., Some(2.), 1., &rule);
        assert_eq!(gait.stand_time, 0.5 + dt);
    }

    #[test]
    fn gait_pose_selects_ends_exactly_and_blends_between() {
        let a = Transform::from_translation(Vec3::ZERO).with_rotation(Quat::from_rotation_y(0.3));
        let b = Transform::from_translation(Vec3::new(2., 0., 0.)).with_rotation(Quat::from_rotation_y(1.3));
        let state = |weight| Locomotion { weight, ..Default::default() };
        assert_eq!(state(0.).pose(|| a, || panic!("权重为 0 时不应采样移动动作")), a);
        assert_eq!(state(1.).pose(|| panic!("权重为 1 时不应采样站立动作"), || b), b);
        assert_eq!(state(0.5).pose(|| a, || b), blend(a, b, 0.5));
    }
}
