//! 站立、前进、后退与同步步幅。调用方提供动作、归一化速度和播放倍率。
use crate::{
    motion,
    skin::{Bone, Clip},
};
use bevy::prelude::*;

const RULE: motion::BlendRule = motion::BlendRule {
    rise: motion::Rate::Duration(0.14),
    fall: motion::Rate::Duration(0.16),
    reset_move: true,
    reset_stand: false,
};

#[derive(Default)]
pub struct Gait {
    state: motion::Locomotion,
    back: f32,
    cadence: f32,
}

impl Gait {
    pub fn phase(&self) -> Option<f32> {
        (self.state.moving && self.state.weight > 0.2).then_some(self.state.move_time)
    }

    /// 每帧推进，顺序为站立、前进、后退。速度按动作参考移速归一化，方向单独指定。
    pub fn advance(
        &mut self,
        dt: f32,
        clips: [&Clip; 3],
        speed: f32,
        backwards: bool,
        playback: f32,
    ) {
        let [idle, run, back] = clips;
        let moving = speed > 0.;
        if moving {
            let target = if backwards { 1. } else { 0. };
            let step = dt / 0.14;
            self.back = if self.state.weight == 0. {
                target
            } else {
                self.back + (target - self.back).clamp(-step, step)
            };
        }
        let duration = if backwards {
            back.duration
        } else {
            run.duration
        };
        let cadence = speed * playback / duration;
        let gain = 1. - (-dt * 18.).exp();
        let previous = self.cadence;
        self.cadence = previous + (cadence - previous) * gain;
        // 对本帧的步频积分，低帧率下也不会在加减速时跳过不同数量的步幅。
        let phase = previous * gain / 18. + cadence * (dt - gain / 18.);
        self.state
            .step(dt, moving, idle.duration / playback, None, 0., &RULE);
        self.state.move_time = (self.state.move_time + phase) % 1.;
        if self.state.weight == 0. {
            self.cadence = 0.;
        }
    }

    pub fn sample<'a>(&self, [idle, run, back]: [&'a Clip; 3], playback: f32) -> Sample<'a> {
        let ease = |w: f32| w * w * (3. - 2. * w);
        Sample {
            idle: (idle, self.state.stand_time * playback),
            run: (run, self.state.move_time * run.duration),
            back: (back, self.state.move_time * back.duration),
            moving: ease(self.state.weight),
            reverse: ease(self.back),
        }
    }
}

pub struct Sample<'a> {
    pub idle: (&'a Clip, f32),
    run: (&'a Clip, f32),
    back: (&'a Clip, f32),
    moving: f32,
    reverse: f32,
}

impl Sample<'_> {
    pub fn single_clip(&self) -> Option<(&Clip, f32)> {
        if self.moving == 0. {
            return Some(self.idle);
        }
        if self.moving != 1. {
            return None;
        }
        if self.reverse == 0. {
            Some(self.run)
        } else if self.reverse == 1. {
            Some(self.back)
        } else {
            None
        }
    }

    /// 把三段动作的相位映射到另一套时长不同的轨道。
    pub fn phase_for<'a>(&self, [idle, run, back]: [&'a Clip; 3]) -> Sample<'a> {
        let sync = |(source, time): (&Clip, f32), target: &'a Clip| {
            (target, time / source.duration * target.duration)
        };
        Sample {
            idle: sync(self.idle, idle),
            run: sync(self.run, run),
            back: sync(self.back, back),
            moving: self.moving,
            reverse: self.reverse,
        }
    }

    pub fn pose(&self, joint: usize, rest: &Bone, idle: impl FnOnce() -> Transform) -> Transform {
        let pose = |(clip, time): (&Clip, f32)| clip.tracks[joint].pose(time, rest);
        if self.moving == 0. {
            return idle();
        }
        let moving = if self.reverse == 0. {
            pose(self.run)
        } else if self.reverse == 1. {
            pose(self.back)
        } else {
            motion::blend(pose(self.run), pose(self.back), self.reverse)
        };
        if self.moving == 1. {
            moving
        } else {
            motion::blend(idle(), moving, self.moving)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::Track;

    fn clip(duration: f32, x: f32) -> Clip {
        Clip {
            duration,
            tracks: vec![Track {
                t: vec![[0., x, 0., 0.]],
                q: vec![],
                s: vec![],
            }],
        }
    }

    #[test]
    fn interruptions_blend_from_the_current_ground_pose() {
        let (idle, run, back) = (clip(2., 0.), clip(0.6, 1.), clip(1., -1.));
        let clips = [&idle, &run, &back];
        let rest = Bone {
            parent: None,
            t: Vec3::ZERO,
            q: Quat::IDENTITY,
            s: Vec3::ONE,
        };
        let position = |gait: &Gait| {
            gait.sample(clips, 1.)
                .pose(0, &rest, || Transform::IDENTITY)
                .translation
                .x
        };
        let mut gait = Gait::default();
        gait.advance(0.04, clips, 1., false, 1.);
        let start = position(&gait);
        assert!((0. ..0.5).contains(&start));
        gait.advance(0.02, clips, 0., false, 1.);
        let braking = position(&gait);
        assert!(braking > 0. && braking < start);
        gait.advance(0.02, clips, 1., true, 1.);
        assert!(position(&gait) > 0.);
        gait.advance(0.14, clips, 1., true, 1.);
        assert_eq!(position(&gait), -1.);
        gait.advance(0.16, clips, 0., false, 1.);
        assert_eq!(position(&gait), 0.);
    }

    #[test]
    fn speed_change_keeps_cadence_continuous_and_rider_in_phase() {
        let (idle, run, back) = (clip(2., 0.), clip(0.6, 1.), clip(1., -1.));
        let (rider_idle, rider_run, rider_back) = (clip(2.1, 0.), clip(0.72, 1.), clip(0.9, -1.));
        let clips = [&idle, &run, &back];
        let simulate = |hz: u32| {
            let mut gait = Gait::default();
            let dt = 1. / hz as f32;
            for i in 0..hz {
                let previous = gait.cadence;
                let speed = if i < hz / 2 { 1. } else { 1.6 };
                gait.advance(dt, clips, speed, false, 0.9);
                if i == hz / 2 {
                    assert!(previous < gait.cadence && gait.cadence < 1.6 * 0.9 / run.duration);
                }
            }
            let horse = gait.sample(clips, 0.9);
            let rider = horse.phase_for([&rider_idle, &rider_run, &rider_back]);
            for ((source, t), (target, u)) in [
                (horse.idle, rider.idle),
                (horse.run, rider.run),
                (horse.back, rider.back),
            ] {
                assert!((t / source.duration - u / target.duration).abs() < 1e-6);
            }
            gait.state.move_time
        };
        assert!((simulate(30) - simulate(120)).abs() < 1e-5);
    }
}
