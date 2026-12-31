//! 附近玩家沿服务器坐标样本播放。
use bevy::prelude::*;
use std::collections::VecDeque;

// 位置和跳跃使用同一条延迟播放时间轴。
const DELAY: f64 = 0.240;
const MAX_DELAY: f64 = 0.460;
const BUFFER_MARGIN: f64 = 0.055;
const CONTINUOUS_GAP: f64 = 0.560;
const PACE_WINDOW: f64 = 0.420;
const MAX_CLOCK_OFFSET: f64 = 0.120;
const CLOCK_CORRECTION: f64 = 0.16;
// 只分摊最后一小段已确认的距离，不沿速度外推。
const TAIL_LEAD: f64 = 0.095;
const TAIL_RESERVE: f64 = 0.160;

struct Sample {
    arrived: f64,
    at: f64,
    point: Vec2,
}

#[derive(Default)]
pub struct PeerMotion {
    samples: VecDeque<Sample>,
    moving: Option<bool>,
    original_end: Option<f64>,
    pace: f64,
    delay: f64,
    clock: Option<(f64, f64)>,
    jump: Option<(f64, Vec2, Vec2)>,
    pub speed: f32,
}

impl PeerMotion {
    /// 清空尚未播放的位置和跳跃。调用方同时把根节点移到新坐标。
    pub fn warp(&mut self) {
        self.samples.clear();
        self.moving = None;
        self.original_end = None;
        self.pace = 0.;
        self.delay = 0.;
        self.clock = None;
        self.jump = None;
        self.speed = 0.;
    }

    /// 最新位置的运动提示。停止与上一点同坐标时也要更新。无提示时保持原有播放节奏。
    pub fn set_moving(&mut self, moving: Option<bool>) {
        self.moving = moving;
    }

    pub fn jump(&mut self, now: f64, point: Vec2, velocity: Vec2) {
        let offset = self
            .samples
            .back()
            .filter(|last| now - last.arrived <= self.delay.max(DELAY))
            .map_or(0., |last| last.at - last.arrived);
        self.jump = Some((now + offset, point, velocity));
    }

    pub fn take_jump(&mut self, now: f64) -> Option<(Vec2, Vec2)> {
        if self.jump.is_some_and(|(at, _, _)| self.playback(now) >= at) {
            self.jump
                .take()
                .map(|(_, point, velocity)| (point, velocity))
        } else {
            None
        }
    }

    fn playback(&self, now: f64) -> f64 {
        let target = now - self.delay.max(DELAY);
        self.clock.map_or(target, |(updated, previous)| {
            // 网络变化时轻微调整沿路径前进的速度，不能让读指针停住或倒退。
            let elapsed = (now - updated).max(0.);
            target.clamp(previous + 0.72 * elapsed, previous + 1.12 * elapsed)
        })
    }

    /// 时间以秒计。每帧传入当前显示位置、最近一次收到的位置和参考移速。
    pub fn advance(
        &mut self,
        now: f64,
        dt: f32,
        current: Vec2,
        target: Vec2,
        nominal: f32,
    ) -> Vec2 {
        let nominal = f64::from(nominal.max(1.));
        let before = self.samples.back().map_or(current, |last| last.point);
        if let Some(elapsed) = self.samples.back().map(|last| now - last.arrived)
            && target != before
            && self.pace > 0.
        {
            let distance = f64::from(target.distance(before));
            // 只有距离与连续步行相符的疏包才增加缓冲。停走后重新起步不沿用旧延迟。
            self.delay = if elapsed < CONTINUOUS_GAP && distance >= self.pace * elapsed * 0.45 {
                let reserve = if elapsed > DELAY - 0.02 {
                    (elapsed + BUFFER_MARGIN).min(MAX_DELAY)
                } else {
                    DELAY
                };
                reserve.max(DELAY + (self.delay.max(DELAY) - DELAY) * 0.96)
            } else {
                DELAY
            };
        }
        let playback = self.playback(now);
        let previous_playback = self.clock.map_or(playback - f64::from(dt), |(_, previous)| previous);
        self.clock = Some((now, playback));
        let previous_end = self.original_end;
        if previous_end.is_some() && (target != before || self.moving != Some(true) || self.jump.is_some()) {
            // 新样本或停步已到。重设末段两端，缩短时长时不能把本帧位置往前跳。
            self.original_end = None;
            self.samples[0].point = current;
            self.samples[0].at = previous_playback;
            let remaining = f64::from(before.distance(current)) / self.pace.max(1.);
            self.samples[1].at = previous_playback + remaining.clamp(0.001, TAIL_LEAD);
        }
        if target != before {
            let distance = f64::from(target.distance(before));
            let at = if let Some(last) = self
                .samples
                .back_mut()
                .filter(|last| now - last.arrived <= 2. * self.delay.max(DELAY))
            {
                // 服务端可能把两步合成一个包。先用近期总路程估计步速，再按路程排开位置。
                // 每次小幅校正到收包时钟，避免慢走、变速或网络延迟变化后持续偏移。
                let elapsed = now - last.arrived;
                let has_pace = self.pace > 0.;
                self.pace = if has_pace {
                    self.pace + (distance - self.pace * elapsed) / (PACE_WINDOW + elapsed)
                } else {
                    // 起步时先观察两个真实坐标，慢走或后退时不沿用全速跑的估计。
                    distance / elapsed.max(0.001)
                }
                .clamp(nominal * 0.25, nominal * 1.5);
                let expected = if has_pace {
                    // 分摊末段不能把迟到时间累加到下一包，尤其是最后的停步。
                    previous_end.unwrap_or(last.at) + distance / self.pace
                } else {
                    now
                };
                let offset = ((expected - now) * (1. - CLOCK_CORRECTION))
                    .clamp(-MAX_CLOCK_OFFSET, MAX_CLOCK_OFFSET);
                // 缓冲耗尽后，从上一帧的位置恢复。迟到的包不补播已经过去的位移。
                last.at = last.at.max(previous_playback.min(playback - 0.000_001));
                (now + offset).max(last.at + 0.001)
            } else {
                self.samples.clear();
                self.pace = 0.;
                let start = now - (distance / nominal).clamp(0.04, 0.125);
                self.samples.push_back(Sample {
                    arrived: start,
                    at: start,
                    point: before,
                });
                now
            };
            self.samples.push_back(Sample {
                arrived: now,
                at,
                point: target,
            });
        }
        if self.original_end.is_none() && self.moving == Some(true) && self.pace > 0. && self.samples.len() == 2
            && self.jump.is_none() && previous_playback >= self.samples[0].at
        {
            let last = &self.samples[1];
            let end = last.at.max(last.arrived);
            if now - last.arrived > TAIL_RESERVE && playback >= end - TAIL_LEAD
                && previous_playback < end && current != last.point
            {
                self.samples[0].point = current;
                self.samples[0].at = previous_playback;
                self.original_end = Some(self.samples[1].at);
                self.samples[1].at = end + TAIL_RESERVE;
            }
        }
        while let Some(next) = self.samples.get(1) {
            let arrived = next.arrived;
            if self.samples.len() == 2
                && self.samples[0].at <= previous_playback
                && next.at <= playback + f64::from(dt)
                && arrived > playback.max(next.at)
            {
                // 下一包尚未到达，末段即将播完。把剩余路程播到原收包时刻，避免提前停住。
                self.samples[0].point = current;
                self.samples[0].at = previous_playback;
                self.samples[1].at = arrived;
                break;
            }
            if next.at > playback {
                break;
            }
            self.samples.pop_front();
            self.original_end = None;
        }
        let point = if let Some(from) = self.samples.front() {
            self.samples.get(1).map_or(from.point, |to| {
                let weight = ((playback - from.at) / (to.at - from.at)).clamp(0., 1.);
                from.point + (to.point - from.point) * weight as f32
            })
        } else {
            current
        };
        self.speed = if dt > 0. && point != current {
            (point.distance(current) / dt).min((nominal * 1.5) as f32)
        } else {
            0.
        };
        point
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_follows_playback_once() {
        let mut path = PeerMotion::default();
        path.jump(2., Vec2::X, Vec2::Y);
        assert!(path.take_jump(2.23).is_none());
        assert_eq!(path.take_jump(2.25), Some((Vec2::X, Vec2::Y)));
        assert!(path.take_jump(3.).is_none());
    }

    #[test]
    fn steady_packets_do_not_make_the_player_brake_every_frame() {
        for hz in [30, 60, 120] {
            let mut path = PeerMotion::default();
            let mut point = Vec2::ZERO;
            for frame in 1..=hz * 2 {
                let now = f64::from(frame) / f64::from(hz);
                let target = Vec2::X * (0.4 * f32::floor((now.min(1.) + 1e-8) as f32 * 10.));
                point = path.advance(now, 1. / hz as f32, point, target, 4.);
                if (0.38..1.22).contains(&now) {
                    assert!(
                        (path.speed - 4.).abs() < 0.65,
                        "{hz} Hz {now}：{}",
                        path.speed
                    );
                }
            }
            assert_eq!(point, Vec2::X * 4.);
            assert_eq!(path.speed, 0.);
        }
    }

    #[test]
    fn playback_preserves_turns_and_clears_queued_motion_on_teleport() {
        let mut path = PeerMotion::default();
        let first = Vec2::new(0.4, 0.);
        let second = Vec2::new(0.4, 0.32);
        let from = path.advance(0.09, 0.01, Vec2::ZERO, first, 4.);
        let mid = path.advance(0.29, 0.20, from, second, 4.);
        assert!(mid.x > 0. && mid.x < first.x && mid.y == 0.);
        let turn = path.advance(0.365, 0.075, mid, second, 4.);
        assert_eq!(turn.x, first.x);
        assert!(turn.y > 0. && turn.y < second.y);
        path.jump(0.365, second, Vec2::Y);
        assert!(path.take_jump(0.49).is_none());
        path.warp();
        let exit = Vec2::splat(250.);
        assert!(path.take_jump(0.6).is_none());
        assert_eq!(path.advance(0.6, 0.01, exit, exit, 4.), exit);
    }

    #[test]
    fn coalesced_public_packets_play_without_pauses() {
        // 在浏览器实测的连续位置包间隔内匀速移动，覆盖不同渲染帧率的取包时刻。
        let arrivals = [
            0.088, 0.264, 0.396, 0.601, 0.730, 0.891, 1.097, 1.182, 1.330,
        ];
        for hz in [30, 60, 120] {
            let mut path = PeerMotion::default();
            let mut point = Vec2::ZERO;
            for frame in 1..=hz * 2 {
                let now = f64::from(frame) / f64::from(hz);
                let sample = arrivals
                    .iter()
                    .copied()
                    .take_while(|&at| at <= now)
                    .last()
                    .unwrap_or(0.);
                point = path.advance(
                    now,
                    1. / hz as f32,
                    point,
                    Vec2::X * (4. * sample as f32),
                    4.,
                );
                if (0.28..1.56).contains(&now) {
                    assert!(path.speed > 2.5, "{hz} Hz {now:.3}：{}", path.speed);
                }
            }
            assert_eq!(point, Vec2::X * (4. * 1.330));
            assert_eq!(path.speed, 0.);
        }
    }

    #[test]
    fn repeated_late_updates_adapt_without_stopping_or_passing_the_last_point() {
        for hz in [20, 30, 60] {
            let mut motion = PeerMotion::default();
            let mut point = Vec2::ZERO;
            let mut sample = 0.;
            let mut due = 0.12;
            let mut gaps = [0.31, 0.12, 0.34, 0.12].into_iter().cycle();
            for frame in 1..hz * 8 {
                let now = f64::from(frame) / f64::from(hz);
                if now + 1e-9 >= due && due < 6. {
                    sample = due;
                    due += gaps.next().unwrap();
                }
                let confirmed = Vec2::X * (4. * sample as f32);
                point = motion.advance(now, 1. / hz as f32, point, confirmed, 4.);
                assert!(point.x <= confirmed.x, "{hz} Hz {now:.3} 越过确认位置");
                if (2.5..6.).contains(&now) {
                    assert!(motion.speed > 0.35, "{hz} Hz {now:.3}：连续移动中断");
                }
            }
            assert_eq!(point, Vec2::X * (4. * sample as f32));
            assert_eq!(motion.speed, 0.);
        }
    }

    #[test]
    fn alternating_packet_distances_do_not_change_a_steady_running_speed() {
        // 发送端每 80 毫秒取样。接收端每 120 毫秒交替取到一步或两步。
        for hz in [30, 60, 120] {
            for pace in [2., 4.] {
                let mut path = PeerMotion::default();
                let mut point = Vec2::ZERO;
                for frame in 1..=hz * 4 {
                    let now = f64::from(frame) / f64::from(hz);
                    let packets = ((now.min(3.) + 1e-8) / 0.12) as u32;
                    let steps = packets + packets / 2;
                    let target = Vec2::X * (steps as f32 * 0.08 * pace);
                    point = path.advance(now, 1. / hz as f32, point, target, 4.);
                    if (1.0..3.15).contains(&now) {
                        assert!(
                            (path.speed - pace).abs() < pace * 0.25,
                            "{hz} Hz {now:.3} 秒，步速 {}，预期 {pace}",
                            path.speed
                        );
                    }
                }
                assert_eq!(point, Vec2::X * (37. * 0.08 * pace));
                assert_eq!(path.speed, 0.);
            }
        }
    }

    #[test]
    fn a_new_walk_uses_the_first_two_real_positions_to_estimate_speed() {
        let mut path = PeerMotion::default();
        path.advance(0.09, 0.01, Vec2::ZERO, Vec2::X * 0.16, 4.);
        path.advance(0.21, 0.01, Vec2::ZERO, Vec2::X * 0.376, 4.);
        assert!((path.pace - 1.8).abs() < 1e-5);
        assert_eq!(path.samples.back().unwrap().at, 0.21);
    }

    #[test]
    fn late_packet_resumes_from_the_last_rendered_position() {
        let mut path = PeerMotion::default();
        let first = Vec2::X * 0.4;
        path.advance(0.10, 0.01, Vec2::ZERO, first, 4.);
        assert_eq!(path.advance(0.44, 0.01, first, first, 4.), first);
        let second = Vec2::X * 1.6;
        let point = path.advance(0.45, 0.01, first, second, 4.);
        assert!(
            point.x > first.x && point.distance(first) < 0.08,
            "{point:?}"
        );
        assert_eq!(path.advance(0.85, 0.01, point, second, 4.), second);
    }

    #[test]
    fn last_segment_keeps_moving_until_the_original_playback_deadline() {
        let mut path = PeerMotion::default();
        path.samples.extend([
            Sample {
                arrived: 0.12,
                at: 0.12,
                point: Vec2::ZERO,
            },
            Sample {
                arrived: 0.29,
                at: 0.235,
                point: Vec2::X * 0.32,
            },
        ]);
        let last_frame = Vec2::X * 0.28;
        let endpoint = Vec2::X * 0.32;
        let point = path.advance(0.49, 1. / 60., last_frame, endpoint, 4.);
        assert!(point.x > last_frame.x && point.x < endpoint.x);
        assert_eq!(path.advance(0.54, 0.05, point, endpoint, 4.), endpoint);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn run(stop: Option<usize>) -> Vec<f32> {
        let mut path = PeerMotion::default();
        let mut point = Vec2::ZERO;
        let mut xs = vec![];
        for frame in 0..=130 {
            let now = frame as f64 / 100.;
            let target = 0.4 * ((frame / 10).min(6) as f32);
            if frame == 0 {
                path.set_moving(Some(true));
            }
            if Some(frame) == stop {
                path.set_moving(Some(false));
            }
            let next = path.advance(now, 0.01, point, Vec2::X * target, 4.);
            assert!(next.x >= point.x && next.x <= target && next.y == 0.);
            point = next;
            xs.push(point.x);
        }
        xs
    }

    #[test]
    fn confirmed_progress_survives_one_gap_but_never_extrapolates() {
        let x = run(None);
        assert!(x[96] > x[84]);
        assert_eq!(x[130], 2.4);
    }

    #[test]
    fn same_point_stop_cancels_reserve_even_during_tail() {
        assert_eq!(run(Some(60))[85], 2.4);
        assert_eq!(run(Some(81))[91], 2.4);
    }

    #[test]
    fn warp_forgets_the_motion_hint() {
        let mut path = PeerMotion::default();
        path.set_moving(Some(true));
        path.warp();
        assert_eq!(path.moving, None);
        assert_eq!(path.original_end, None);
    }
}
