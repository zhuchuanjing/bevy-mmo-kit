//! 角色垂直运动：水平坐标始终以服务器为准，垂直运动只在客户端按重力积分。
use bevy::prelude::*;

/// 跳跃参数。重力与跳跃高度由各游戏按自己的原版规则给出。
#[derive(Clone, Copy, Debug)]
pub struct Jump {
    pub gravity: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, Resource)]
pub struct Movement {
    pub velocity: Vec2,
    pub backwards: bool,
    pub airborne: bool,
    pub falling: bool,
    pub clock: f32,
    pub landed: Option<f32>,
    pub altitude: f32,
    vertical: f32,
    ceiling: f32,
}

impl Movement {
    pub fn launch(&mut self, ground: f32, velocity: Vec2, jump: Jump) {
        self.velocity = velocity;
        self.airborne = true;
        self.falling = false;
        self.landed = None;
        self.clock = 0.;
        self.altitude = ground;
        self.ceiling = ground + jump.height;
        self.vertical = (2. * jump.gravity * jump.height).sqrt();
    }

    /// 推进一帧，返回本帧是否落地。
    pub fn advance(&mut self, ground: f32, dt: f32, jump: Jump) -> bool {
        if !self.airborne {
            self.altitude = ground;
            if let Some(t) = &mut self.landed {
                *t += dt;
                if *t > 1. {
                    self.landed = None;
                }
            }
            return false;
        }
        self.vertical -= jump.gravity * dt;
        self.clock += dt;
        if !self.falling && (self.vertical <= 0. || self.altitude >= self.ceiling) {
            self.falling = true;
            self.clock = 0.;
        }
        self.altitude += self.vertical * dt;
        if self.altitude <= ground {
            self.altitude = ground;
            self.airborne = false;
            self.landed = Some(0.);
            self.velocity = Vec2::ZERO;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 经典版 XYClientCommon.PlayerJump 的重力与跳跃高度。
    const JUMP: Jump = Jump { gravity: 9.8, height: 1.5 };

    #[test]
    fn jump_arc_follows_player_jump_frame_by_frame() {
        for hz in [24, 60, 144] {
            let mut jump = Movement::default();
            jump.launch(150., Vec2::X * 4., JUMP);
            let dt = 1. / hz as f32;
            let mut y = 150.;
            let mut v = (2f32 * 9.8 * 1.5).sqrt();
            for _ in 1..=hz * 2 {
                v -= 9.8 * dt;
                y += v * dt;
                assert_eq!(jump.advance(150., dt, JUMP), y <= 150.);
                assert_eq!(jump.altitude, y.max(150.));
                assert_eq!(jump.falling, v <= 0.);
                if !jump.airborne {
                    break;
                }
            }
            assert_eq!(jump.landed, Some(0.));
        }
    }

    #[test]
    fn other_gravity_and_height_keep_the_same_arc_shape() {
        let jump = Jump { gravity: 20., height: 3. };
        let mut movement = Movement::default();
        movement.launch(0., Vec2::ZERO, jump);
        let mut top = 0f32;
        let dt = 1. / 240.;
        while movement.airborne {
            movement.advance(0., dt, jump);
            top = top.max(movement.altitude);
        }
        // 起跳速度按 2gh 给出，峰值高度与给定高度一致。
        assert!((top - 3.).abs() < 0.05, "峰值 {top}");
        assert_eq!(movement.landed, Some(0.));
    }
}
