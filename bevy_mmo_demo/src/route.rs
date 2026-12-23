//! 卧龙村巡游路径。预先按弧长采样，逐段检查半米格、实体墙面和脚下支撑面。
use super::village::Village;
use bevy::prelude::*;
use bevy_mmo_kit::{
    camera_probe::Occluders,
    collision::{Blocking, Models},
    ground::{Ground, Parts},
};

pub const HOME: [Vec2; 2] = [Vec2::new(527.65, 77.), Vec2::new(529., 76.8)];
pub const HOME_YAW: [f32; 2] = [-2.78, 2.94];
pub const SPEED: f32 = 4.;

#[derive(Resource)]
pub struct Walk {
    pub ground: Ground,
    pub solids: Occluders,
    pub paths: [Path; 2],
    pub rides: [Path; 2],
}

pub struct Path {
    points: Vec<(f32, Vec2)>,
    pub stops: Vec<(f32, Vec2)>,
    pub stop: f32,
    pub length: f32,
}

impl Path {
    fn new(start: Vec2, goals: &[Vec2], ground: &Ground) -> Self {
        // 与正式游戏点击 NPC 一致。路径节点直接使用玩家寻路结果，镜头可以前瞻，人物不抄近道。
        let range = (8f32 * 8. * 0.15).sqrt();
        let route = bevy_mmo_kit::trail::itinerary(ground, start, goals, range).expect("任务引导目标不可达");
        let mut points = vec![(0., start)];
        let mut length = 0.;
        for p in route {
            length += points.last().unwrap().1.distance(p);
            points.push((length, p));
        }
        // 按路线顺序寻找首次进入交互范围的节点。同一师门的两次访问不能合并。
        let mut next = 0;
        let stops = goals
            .iter()
            .map(|&goal| {
                next += points[next..].iter().position(|(_, p)| p.distance(goal) <= range + 0.001).expect("未经过任务目标");
                (points[next].0, goal)
            })
            .collect();
        Self { points, stops, length, stop: length }
    }

    pub fn destination(&self, d: f32) -> usize {
        self.stops.partition_point(|(at, _)| *at <= d).min(self.stops.len() - 1)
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
        let stops: [[Vec2; 12]; 2] = serde_json::from_slice(&village.read("stops.json")).expect("任务目标表损坏");
        let paths = stops.map(|s| Path::new(s[0], &s[1..=5], &ground));
        let rides = std::array::from_fn(|i| Path::new(paths[i].at(paths[i].length), &stops[i][6..], &ground));
        Self { ground, solids, paths, rides }
    }

    pub fn position(&self, p: Vec2) -> Vec3 {
        Vec3::new(p.x, self.ground.elevation(p), -p.y)
    }
}

#[test]
fn original_quest_stops_follow_player_navigation() {
    let village = Village::from_assets(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"), "astc");
    let walk = Walk::load(&village);
    for (path, ride) in walk.paths.iter().zip(&walk.rides) {
        assert_eq!(path.at(path.length), ride.at(0.));
        let mut count = 0;
        for road in [path, ride] {
            for pair in road.points.windows(2) {
                let [(_, a), (_, b)] = [pair[0], pair[1]];
                let n = (a.distance(b) / 0.145).ceil() as usize;
                let mut last = a;
                for i in 1..=n {
                    let p = a.lerp(b, i as f32 / n as f32);
                    assert!(walk.ground.clear(last, p) && walk.ground.step(last, p - last).distance(p) < 0.0002, "原版玩家路线受阻 {last} {p}");
                    assert!(walk.ground.stand(p).is_some());
                    last = p;
                    count += 1;
                }
            }
        }
        println!("任务路线步行 {:.2} 米、骑行 {:.2} 米，{count} 段检查", path.length, ride.length);
        assert!(path.length > 150. && ride.length > 630.);
    }
}
