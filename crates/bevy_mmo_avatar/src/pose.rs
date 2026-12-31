//! 逐帧更新动作过渡、局部姿态复用和骨链旋转滞后。
use crate::{
    motion,
    skin::{Bone, Clip},
};
use bevy::prelude::*;

/// 每个角色独立推进动作过渡。动作标识由稳定的片段地址和可选起始时间组成。
#[derive(Default)]
pub struct BattleTransition {
    action: Option<(usize, Option<bevy::platform::time::Instant>)>,
    elapsed: f32,
    weight: f32,
    capture_pending: bool,
    capture: bool,
    previous: Vec<Transform>,
}

impl BattleTransition {
    const DURATION: f32 = 0.1;

    /// 即使本帧不采样骨骼也要调用。切换时从最近一次显示的姿态混合。
    pub fn step(
        &mut self,
        dt: f32,
        bones: usize,
        clip: Option<&Clip>,
        start: Option<bevy::platform::time::Instant>,
        active: bool,
        sampled: bool,
    ) {
        let action = clip
            .filter(|_| active)
            .map(|clip| (std::ptr::from_ref(clip).addr(), start));
        if !active {
            self.elapsed = Self::DURATION;
            self.capture_pending = false;
        } else if action != self.action {
            // 掉帧后切换也先取可见姿态，避免用整段掉帧时间直接跳到新动作。
            self.elapsed = dt.min(1. / 60.);
            self.capture_pending = true;
        } else {
            self.elapsed = (self.elapsed + dt).min(Self::DURATION);
        }
        self.action = action;
        // 远处未采样时照常走时钟，等真正写骨骼时再记录可见姿态。
        self.capture = sampled && self.capture_pending && self.elapsed < Self::DURATION;
        if self.capture && self.previous.len() != bones {
            self.previous.resize(bones, Transform::IDENTITY);
        }
        if sampled {
            self.capture_pending = false;
        }
        let progress = self.elapsed / Self::DURATION;
        self.weight = progress * progress * (3. - 2. * progress);
    }

    /// 采样帧中对每个关节调用一次。
    pub fn apply(&mut self, bone: usize, mut current: Mut<Transform>, pose: Transform) {
        if self.weight < 1.
            && let Some(previous) = self.previous.get_mut(bone)
        {
            if self.capture {
                *previous = *current;
            }
            current.set_if_neq(motion::blend(*previous, pose, self.weight));
        } else {
            current.set_if_neq(pose);
        }
    }
}

/// 每帧在同一骨架、片段和精确采样时刻之间共享局部变换。
/// 一个槽位只保留首个样本，其他时刻返回 None，由调用方单独采样。
#[derive(Default)]
pub struct SharedPose {
    key: Option<(usize, usize, u32)>,
    joints: Vec<Transform>,
}

impl SharedPose {
    /// 每帧开始时重置，保留已分配的关节缓冲区。
    pub fn begin_frame(&mut self) {
        self.key = None;
    }

    /// 同一时刻和骨架共用采样结果。槽位已用于另一姿态时直接逐骨采样，不覆盖仍在复用的结果。
    /// 每个实例由调用方写入自己的骨骼，可独立应用过渡和挂点约束。
    pub fn apply(
        &mut self,
        clip: &Clip,
        at: f32,
        rest: &[Bone],
        joints: &[Entity],
        mut write: impl FnMut(usize, Entity, Transform),
    ) {
        assert_eq!(joints.len(), rest.len(), "骨骼节点与绑定数量不符");
        if let Some(pose) = self.sample(clip, at, rest) {
            for (i, (&entity, &local)) in joints.iter().zip(pose).enumerate() {
                write(i, entity, local);
            }
        } else {
            for (i, &entity) in joints.iter().enumerate() {
                write(i, entity, clip.tracks[i].pose(at, &rest[i]));
            }
        }
    }

    /// 同一帧内片段和骨架地址须保持稳定，内容不能变更。
    pub fn sample(&mut self, track: &Clip, at: f32, rest: &[Bone]) -> Option<&[Transform]> {
        let key = (
            std::ptr::from_ref(track).addr(),
            rest.as_ptr().addr(),
            at.to_bits(),
        );
        if self.key.is_none() {
            self.joints.clear();
            self.joints.extend(
                rest.iter()
                    .enumerate()
                    .map(|(i, b)| track.tracks[i].pose(at, b)),
            );
            self.key = Some(key);
        }
        (self.key == Some(key) && self.joints.len() == rest.len()).then_some(&self.joints)
    }
}

/// 跟随绝对旋转，限制各节相对原始姿态的偏差。
#[derive(Clone, Copy)]
pub struct RotationLag {
    source: Quat,
    shown: Quat,
}

impl RotationLag {
    pub fn new(source: Quat) -> Self {
        Self {
            source,
            shown: source,
        }
    }

    /// dt 和时间常数 tau 以秒计，limit 以弧度计。输入与输出均为单位四元数。
    pub fn step(&mut self, target: Quat, dt: f32, tau: f32, limit: f32) -> Quat {
        if dt <= 0. {
            return self.shown;
        }
        if tau <= 0. || limit <= 0. {
            *self = Self::new(target);
            return target;
        }
        // 按两次采样间的旋转积分，避免低帧率时直接丢失拖尾。每节跟随
        // 原姿态的绝对朝向，限制总偏差，避免骨链的误差逐级叠加。
        let x = dt / tau;
        let gain = -(-x).exp_m1();
        let mean = self.source.lerp(target, (1. / gain - 1. / x).clamp(0., 1.));
        let next = self.shown.lerp(mean, gain);
        let angle = next.angle_between(target);
        self.source = target;
        // 快速转身时逐渐收紧拖尾，避免一碰角度上限就突变为跟随全速。
        let excess = angle - 0.6 * limit;
        self.shown = if excess <= 0. {
            next
        } else {
            let bounded = if angle >= 1.4 * limit {
                limit
            } else {
                angle - excess * excess / (1.6 * limit)
            };
            target.slerp(next, bounded / angle)
        };
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_only_identical_samples_and_reset_every_frame() {
        let rest = [Bone {
            parent: None,
            t: Vec3::X,
            q: Quat::IDENTITY,
            s: Vec3::ONE,
        }];
        let other = [Bone {
            parent: None,
            t: Vec3::Y,
            q: Quat::IDENTITY,
            s: Vec3::ONE,
        }];
        let clip = Clip {
            duration: 1.,
            tracks: vec![crate::skin::Track {
                t: vec![],
                q: vec![],
                s: vec![],
            }],
        };
        let mut slot = SharedPose::default();
        let ptr = slot.sample(&clip, 0.5, &rest).unwrap().as_ptr();
        assert_eq!(slot.sample(&clip, 0.5, &rest).unwrap().as_ptr(), ptr);
        assert!(slot.sample(&clip, 0.5, &other).is_none());
        assert!(slot.sample(&clip, 0.5_f32.next_up(), &rest).is_none());
        for (bones, expected) in [(&rest, Vec3::X), (&other, Vec3::Y), (&rest, Vec3::X)] {
            let mut sampled = 0;
            slot.apply(&clip, 0.5, bones, &[Entity::PLACEHOLDER], |i, joint, local| {
                assert_eq!((i, joint, local.translation), (0, Entity::PLACEHOLDER, expected));
                sampled += 1;
            });
            assert_eq!(sampled, 1);
        }
        slot.begin_frame();
        assert_eq!(
            slot.sample(&clip, 0.5, &other).unwrap()[0].translation,
            Vec3::Y
        );
    }

    #[test]
    fn interrupted_combat_action_blends_from_the_pose_on_screen() {
        let mut world = World::new();
        let joint = world.spawn(Transform::IDENTITY).id();
        let attack = Clip {
            duration: 1.,
            tracks: vec![],
        };
        let hurt = Clip {
            duration: 0.4,
            tracks: vec![],
        };
        let pose = |x| Transform::from_xyz(x, 0., 0.);
        let mut blend = BattleTransition::default();
        blend.step(0.02, 1, Some(&attack), None, true, true);
        blend.apply(0, world.get_mut(joint).unwrap(), pose(1.));
        let start = world.get::<Transform>(joint).unwrap().translation.x;
        assert!(start > 0. && start < 0.2);
        blend.step(0.02, 1, Some(&hurt), None, true, true);
        blend.apply(0, world.get_mut(joint).unwrap(), pose(-1.));
        let interrupted = world.get::<Transform>(joint).unwrap().translation.x;
        assert!(interrupted < start && interrupted > -0.1);
        blend.step(0.02, 1, None, None, true, true);
        blend.apply(0, world.get_mut(joint).unwrap(), pose(0.));
        let released = world.get::<Transform>(joint).unwrap().translation.x;
        assert!(released > interrupted && released.abs() < interrupted.abs());
        blend.step(0.1, 1, None, None, true, true);
        blend.apply(0, world.get_mut(joint).unwrap(), pose(0.));
        assert_eq!(*world.get::<Transform>(joint).unwrap(), Transform::IDENTITY);
    }

    #[test]
    fn skipped_bone_sample_preserves_the_visible_pose() {
        let mut world = World::new();
        let joint = world.spawn(Transform::from_xyz(4., 0., 0.)).id();
        let hurt = Clip {
            duration: 0.4,
            tracks: vec![],
        };
        let mut blend = BattleTransition::default();
        blend.step(0.016, 1, Some(&hurt), None, true, false);
        assert_eq!(world.get::<Transform>(joint).unwrap().translation.x, 4.);
        blend.step(0.016, 1, Some(&hurt), None, true, true);
        let hurt_pose = Transform::from_xyz(10., 0., 0.);
        blend.apply(0, world.get_mut(joint).unwrap(), hurt_pose);
        let displayed = world.get::<Transform>(joint).unwrap().translation.x;
        assert!(displayed > 4. && displayed < 7.);
        blend.step(0.1, 1, Some(&hurt), None, true, true);
        blend.apply(0, world.get_mut(joint).unwrap(), hurt_pose);
        assert_eq!(*world.get::<Transform>(joint).unwrap(), hurt_pose);
    }

    #[test]
    fn cloth_follows_turns_with_bounded_frame_independent_lag() {
        let turn = |hz: usize, depth| {
            let (tau, limit) = [(0.012, 0.035), (0.027, 0.08), (0.044, 0.15), (0.062, 0.21)][depth];
            let mut state = RotationLag::new(Quat::IDENTITY);
            let dt = 1. / hz as f32;
            for i in 1..=hz {
                let q = Quat::from_rotation_y(i as f32 * dt * 1.5);
                state.step(if i % 2 == 0 { q } else { -q }, dt, tau, limit);
            }
            let lag = state.shown.angle_between(Quat::from_rotation_y(1.5));
            let target = Quat::from_rotation_y(-1.5);
            assert!(state.step(target, dt, tau, limit).angle_between(target) < 0.211);
            for _ in 0..hz {
                state.step(target, dt, tau, limit);
            }
            assert!(
                state.shown.abs_diff_eq(target, 0.00001)
                    || state.shown.abs_diff_eq(-target, 0.00001)
            );
            lag
        };
        for depth in 0..4 {
            assert!((turn(30, depth) - turn(120, depth)).abs() < 0.001);
        }
        assert!(turn(60, 3) > turn(60, 0) * 4.);
    }
}
