//! 卧龙村巡游路径。预先按弧长采样，逐段检查半米格、实体墙面和脚下支撑面。
use super::village::Village;
use bevy::prelude::*;
use bevy_mmo_kit::{
    camera_probe::Occluders,
    collision::{Blocking, Models},
    ground::{Ground, Parts},
};

pub const HOME: [Vec2; 2] = [Vec2::new(527.65, 77.), Vec2::new(529., 76.8)];
pub const SPEED: f32 = 4.;

#[derive(Resource)]
pub struct Walk {
    pub ground: Ground,
    pub solids: Occluders,
    pub paths: [Path; 2],
}

pub struct Path {
    points: Vec<(f32, Vec2)>,
    pub stop: f32,
    pub length: f32,
}

impl Path {
    fn new(home: Vec2, ground: &Ground) -> Self {
        let controls = [
            home,
            Vec2::new(527., 79.1),
            Vec2::new(520., 77.8),
            Vec2::new(509., 80.),
            Vec2::new(500., 83.),
            Vec2::new(490., 82.),
            Vec2::new(480., 76.),
            Vec2::new(475., 72.),
            Vec2::new(475., 66.),
            Vec2::new(480., 61.),
            Vec2::new(492., 60.),
            Vec2::new(498., 64.),
            Vec2::new(500., 72.),
            Vec2::new(506., 77.1),
            Vec2::new(516., 78.),
            Vec2::new(526., 79.1),
            home,
        ];
        let mut points = vec![(0., home)];
        let mut length = 0.;
        let mut stop = 0.;
        for i in 1..controls.len() - 1 {
            let b = controls[i];
            let a = if i == 1 { home } else { controls[i - 1].midpoint(b) };
            let c = if i == controls.len() - 2 { home } else { controls[i + 1].midpoint(b) };
            for n in 1..=160 {
                let t = n as f32 / 160.;
                let p = a.lerp(b, t).lerp(b.lerp(c, t), t);
                let last = points.last().unwrap().1;
                assert!(ground.clear(last, p) && ground.step(last, p - last).distance(p) < 0.0002, "巡游段 {i} 穿过阻挡或墙体 {last:?} → {p:?}");
                length += last.distance(p);
                points.push((length, p));
            }
            if i == 9 {
                stop = length;
            }
        }
        info!("巡村全长 {length:.2} 米，环绕点位于 {stop:.2} 米");
        Self { points, length, stop }
    }

    pub fn at(&self, distance: f32) -> Vec2 {
        let d = distance.clamp(0., self.length);
        let end = self.points.partition_point(|(s, _)| *s < d).max(1);
        let (s, a) = self.points[end - 1];
        let (e, b) = self.points[end];
        a.lerp(b, (d - s) / (e - s))
    }

    pub fn yaw(&self, d: f32, span: f32) -> f32 {
        let dir = self.at(d + span) - self.at(d - span);
        (-dir.x).atan2(dir.y)
    }
}

impl Walk {
    pub fn load(village: &Village) -> Self {
        let blocking = Blocking::from_bytes("blocking-1.bin", village.read("blocking-1.bin"), 1, 900, 900, false).unwrap();
        let models = Models::read(&village.read("walls.bin"), &village.read("surfaces.bin"), [1800; 2]).unwrap();
        let ground = Ground::new(Parts {
            map: 1,
            size: [900; 2],
            grid: [513; 2],
            origin: Vec2::ZERO,
            extent: Vec2::splat(900.),
            surface: village.heights.clone(),
            blocking,
            models,
            gates: None,
            exact: None,
            suspended: false,
            terrain_floor: true,
        });
        let solids = Occluders::read(&village.read("camera.bin")[24..]);
        let paths = HOME.map(|home| Path::new(home, &ground));
        Self { ground, solids, paths }
    }

    pub fn position(&self, p: Vec2) -> Vec3 {
        Vec3::new(p.x, self.ground.elevation(p), -p.y)
    }
}

#[test]
fn both_routes_close_and_stay_on_the_ground() {
    let village = Village::from_assets(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"), "astc");
    let walk = Walk::load(&village);
    for (path, home) in walk.paths.iter().zip(HOME) {
        assert!(path.length > 120. && path.at(0.) == home && path.at(path.length) == home);
        let mut last = walk.position(home);
        for &(_, p) in &path.points {
            let pos = walk.position(p);
            assert!(pos.is_finite() && (last.y - pos.y).abs() < 0.2, "支撑面不连续 {last:?} → {pos:?}");
            last = pos;
        }
    }
}
