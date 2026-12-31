//! 仅接收从场景开始的触点。界面与摇杆始终由调用方处理。
use super::{Orbit, OrbitTuning};
use bevy::{
    input::touch::{TouchInput, TouchPhase, Touches},
    prelude::*,
};

struct Finger {
    id: u64,
    pos: Vec2,
}

struct Drag {
    finger: Finger,
    anchor: Vec2,
    started: f64,
    moved: bool,
}

struct Pinch {
    other: Finger,
    span: f32,
    active: bool,
    ended: Option<u64>,
}

/// 一个窗口的单指转镜和双指缩放。坐标单位为逻辑像素。
/// 每帧依次调用 begin_frame、各触点的 track 和 finish_frame。
#[derive(Resource)]
pub struct OrbitTouches {
    first: Option<Drag>,
    pair: Option<Pinch>,
    motion: Vec2,
    ratio: f32,
    paired: bool,
}

impl Default for OrbitTouches {
    fn default() -> Self {
        Self { first: None, pair: None, motion: Vec2::ZERO, ratio: 1., paired: false }
    }
}

const DEAD_ZONE: f32 = 5.;
const MIN_SPAN: f32 = 24.;

impl OrbitTouches {
    /// 失焦、切换地图或禁用输入时取消手势。
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn begin_frame(&mut self) {
        self.motion = Vec2::ZERO;
        self.ratio = 1.;
        self.paired = self.pair.is_some();
    }

    pub fn looking(&self) -> bool {
        self.paired || self.motion != Vec2::ZERO || self.first.as_ref().is_some_and(|d| d.moved)
    }

    /// 包含抬手的那一帧，避免抬指被当作点地或转镜。
    pub fn pinching(&self) -> bool {
        self.paired
    }

    pub fn motion(&self) -> Vec2 {
        self.motion
    }

    /// 张开时小于 1，捏合时大于 1。每帧只乘一次，不再乘时间。
    pub fn zoom_ratio(&self) -> f32 {
        self.ratio
    }

    /// 更新轨道目标距离，不修改视场角和朝向。返回距离是否实际变化。
    pub fn zoom(&self, cam: &mut Orbit, tuning: &OrbitTuning) -> bool {
        if self.ratio == 1. {
            return false;
        }
        let distance = (cam.distance * self.ratio).clamp(tuning.distance.0, tuning.distance.1);
        if distance == cam.distance {
            return false;
        }
        cam.distance = distance;
        true
    }

    /// allow_start 只限制新按下的触点。返回未拖动的单指点击位置、按住秒数。
    pub fn track(&mut self, event: &TouchInput, now: f64, allow_start: bool) -> Option<(Vec2, f64)> {
        let id = event.id;
        let pos = event.position;
        if event.phase == TouchPhase::Started {
            if !allow_start || !pos.is_finite() { return None; }
            self.finish_release();
            if self.pair.is_some() {
                return None;
            }
            if let Some(first) = &mut self.first {
                if first.finger.id == id {
                    return None;
                }
                self.motion = Vec2::ZERO;
                self.paired = true;
                first.moved = true;
                self.pair = Some(Pinch { other: Finger { id, pos }, span: first.finger.pos.distance(pos).max(MIN_SPAN), active: false, ended: None });
            } else {
                self.first = Some(Drag { finger: Finger { id, pos }, anchor: pos, started: now, moved: false });
            }
            return None;
        }
        let first = self.first.as_mut()?;
        let primary = first.finger.id == id;
        if !primary && !self.pair.as_ref().is_some_and(|p| p.other.id == id) {
            return None;
        }
        if event.phase == TouchPhase::Canceled || !pos.is_finite() {
            self.motion = Vec2::ZERO;
            if let Some(other) = self.pair.as_ref().and_then(|p| p.ended)
                && other != id
            {
                self.release(other);
            }
            self.release(id);
            return None;
        }
        if primary {
            first.finger.pos = pos;
        } else if let Some(pair) = &mut self.pair {
            pair.other.pos = pos;
        }
        if event.phase == TouchPhase::Ended {
            // 同帧另一指可能还会移动或抬起，等两指的末尾位置都确定后再计算一次。
            if let Some(pair) = &mut self.pair {
                if let Some(ended) = pair.ended {
                    if id != ended {
                        self.finish_release();
                        self.release(id);
                    }
                } else {
                    pair.ended = Some(id);
                }
                return None;
            }
            let tap = (!first.moved && first.anchor.distance_squared(pos) < DEAD_ZONE * DEAD_ZONE).then_some((pos, now - first.started));
            self.release(id);
            return tap;
        }
        if self.pair.is_none() {
            let delta = pos - first.anchor;
            if self.paired {
                first.anchor = pos;
            } else if first.moved || delta.length_squared() >= DEAD_ZONE * DEAD_ZONE {
                first.moved = true;
                first.anchor = pos;
                self.motion += delta;
            }
        }
        None
    }

    // 同一帧内先后收到两指移动，只按最终间距结算，避免平移时产生假缩放。
    fn measure(&mut self) {
        let (Some(first), Some(pair)) = (&self.first, &mut self.pair) else { return };
        let span = first.finger.pos.distance(pair.other.pos).max(MIN_SPAN);
        if !pair.active && (span - pair.span).abs() < DEAD_ZONE {
            return;
        }
        pair.active = true;
        self.ratio *= pair.span / span;
        pair.span = span;
    }

    fn finish_release(&mut self) {
        if let Some(id) = self.pair.as_ref().and_then(|p| p.ended) {
            self.measure();
            self.release(id);
        }
    }

    fn release(&mut self, id: u64) {
        let Some(first) = &mut self.first else { return };
        if let Some(pair) = self.pair.take() {
            if first.finger.id == id {
                first.finger = pair.other;
            }
            first.anchor = first.finger.pos;
        } else {
            self.first = None;
        }
    }

    /// 未收到结束事件时用当前按压集合修复状态。丢失的手指不触发点击。
    pub fn finish_frame(&mut self, touches: &Touches) {
        self.finish_release();
        if let Some(p) = &self.pair
            && touches.get_pressed(p.other.id).is_none()
        {
            self.release(p.other.id);
        }
        if let Some(d) = &self.first
            && touches.get_pressed(d.finger.id).is_none()
        {
            self.release(d.finger.id);
        }
        self.measure();
    }
}

/// 对捏合产生的距离变化做短暂平滑。保留逻辑距离供下一帧精确计算。
#[derive(Default)]
pub struct ZoomSmoothing {
    remaining: f32,
    last_target: f32,
}

impl ZoomSmoothing {
    pub fn active(&self) -> bool {
        self.remaining != 0.
    }

    /// 返回本帧用于遮挡检测和放置镜头的距离。滚轮或切换视角立即接管。
    pub fn distance(&mut self, target: f32, ratio: f32, dt: f32) -> f32 {
        if ratio != 1. && self.last_target > 0. {
            self.remaining += self.last_target - target;
        } else if target != self.last_target {
            self.remaining = 0.;
        }
        self.last_target = target;
        if self.active() {
            self.remaining *= (-26. * dt.max(0.)).exp();
            if self.remaining.abs() < 0.001 {
                self.remaining = 0.;
            }
        }
        target + self.remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TouchPhase::*;

    fn input(id: u64, phase: TouchPhase, x: f32) -> TouchInput {
        TouchInput { id, phase, position: Vec2::new(x, 80.), window: Entity::PLACEHOLDER, force: None }
    }
    fn down(g: &mut OrbitTouches, scale: f32) {
        g.begin_frame();
        g.track(&input(2, Started, 100. * scale), 0., true);
        g.track(&input(3, Started, 200. * scale), 0., true);
    }

    #[test]
    fn pinch_ignores_ui_and_translation_then_resumes_drag_without_tap() {
        let mut g = OrbitTouches::default();
        g.track(&input(1, Started, 70.), 0., false);
        down(&mut g, 1.);
        g.track(&input(1, Moved, 500.), 0.1, true);
        g.track(&input(2, Moved, 120.), 0.1, true);
        g.track(&input(3, Moved, 220.), 0.1, true);
        g.measure();
        assert_eq!(g.zoom_ratio(), 1.);
        g.track(&input(3, Moved, 222.), 0.11, true);
        g.measure();
        assert_eq!(g.zoom_ratio(), 1.);
        assert_eq!(g.track(&input(2, Ended, 22.), 0.2, false), None);
        g.finish_release();
        assert_eq!(g.zoom_ratio(), 0.5);
        assert!(g.pinching());
        assert_eq!(g.motion(), Vec2::ZERO);
        g.begin_frame();
        g.track(&input(3, Moved, 232.), 0.3, true);
        assert_eq!(g.motion(), Vec2::new(10., 0.));
        assert_eq!(g.track(&input(3, Ended, 232.), 0.3, true), None);
    }

    #[test]
    fn both_end_positions_are_measured_once_in_either_order() {
        for reverse in [false, true] {
            for (x, expected) in [(235., 1.), (335., 0.5)] {
                let mut g = OrbitTouches::default();
                down(&mut g, 1.);
                let mut events = [input(2, Ended, 135.), input(3, Ended, x)];
                if reverse { events.reverse(); }
                for event in events {
                    assert_eq!(g.track(&event, 0.1, false), None);
                }
                g.finish_frame(&Touches::default());
                assert_eq!(g.zoom_ratio(), expected);
                assert_eq!(g.motion(), Vec2::ZERO);
                g.begin_frame();
                assert!(!g.looking());
            }
        }
    }

    #[test]
    fn pinch_ratio_is_independent_of_dpi_and_respects_limits() {
        for scale in [1., 2., 3.] {
            let mut g = OrbitTouches::default();
            down(&mut g, scale);
            let mut cam = Orbit::default();
            let start = cam;
            let t = super::super::tests::keyboard_tuning(200.);
            for (x, expected) in [(300., 2.8), (200., 5.6), (100., 15.), (2000., 1.2)] {
                g.begin_frame();
                g.track(&input(3, Moved, x * scale), 1., false);
                g.measure();
                assert!(g.zoom(&mut cam, &t));
                assert!((cam.distance - expected).abs() < 0.001);
                assert_eq!((cam.pitch, cam.yaw), (start.pitch, start.yaw));
            }
        }
    }

    #[test]
    fn dropped_and_cancelled_fingers_do_not_click_or_carry_scale() {
        let mut g = OrbitTouches::default();
        down(&mut g, 1.);
        assert_eq!(g.track(&input(3, Canceled, 0.), 0.1, false), None);
        assert_eq!(g.track(&input(2, Ended, 100.), 1., false), None);
        assert_eq!(g.zoom_ratio(), 1.);
        down(&mut g, 1.);
        g.finish_frame(&Touches::default());
        g.begin_frame();
        assert!(!g.looking());
        g.track(&input(4, Started, 400.), 1., true);
        assert_eq!(g.track(&input(4, Ended, 400.), 2., false), Some((Vec2::new(400., 80.), 1.)));
    }

    #[test]
    fn easing_settles_and_does_not_delay_mouse() {
        let mut s = ZoomSmoothing::default();
        assert_eq!(s.distance(6., 1., 0.05), 6.);
        assert!((3.01..5.99).contains(&s.distance(3., 0.5, 0.05)));
        for _ in 0..12 {
            s.distance(3., 1., 0.05);
        }
        assert!(!s.active());
        assert_eq!(s.distance(9., 1., 0.05), 9.);
    }
}
