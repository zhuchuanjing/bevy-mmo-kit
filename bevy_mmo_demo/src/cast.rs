use super::village::{Village, model_texture};
use bevy::{mesh::skinning::SkinnedMeshInverseBindposes, prelude::*};
use bevy_mmo_kit::{
    skin::{self, Bone, Clip, Part},
    surface::Surface,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Actor {
    nodes: Vec<Bone>,
    parts: Vec<Part>,
    idle: Clip,
    run: Clip,
    ride_stand: Option<Clip>,
    ride_move: Option<Clip>,
    saddle: Option<usize>,
    playback: Option<f32>,
    standard_speed: Option<f32>,
}

#[derive(Component)]
pub struct Pose {
    index: usize,
    home: Transform,
    nodes: Vec<Bone>,
    joints: Vec<Entity>,
    idle: Clip,
    run: Clip,
    ride: Option<(Clip, Clip)>,
    horse: Option<(usize, f32, f32)>,
}

pub fn spawn(
    mut commands: Commands,
    village: Res<Village>,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut poses: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    use crate::route::{HOME, HOME_YAW};
    for (index, (file, x, z, angle, size)) in
        [("man.msgpack", HOME[0].x, -HOME[0].y, HOME_YAW[0], 1.), ("woman.msgpack", HOME[1].x, -HOME[1].y, HOME_YAW[1], 1.), ("pony.msgpack", 530.55, -77.4, 2.05, 0.73)]
            .into_iter()
            .enumerate()
    {
        let actor: Actor = rmp_serde::from_slice(&village.read(file)).unwrap();
        actor.idle.validate(&actor.nodes).unwrap();
        assert!(actor.idle.duration > 0., "{file} 待机动作时长为零");
        actor.run.validate(&actor.nodes).unwrap();
        let ride = actor.ride_stand.zip(actor.ride_move);
        if let Some((stand, run)) = &ride {
            stand.validate(&actor.nodes).unwrap();
            run.validate(&actor.nodes).unwrap();
        }
        let horse = actor.saddle.map(|i| (i, actor.standard_speed.unwrap(), actor.playback.unwrap()));
        assert!(actor.run.duration > 0. && ride.is_some() == (index < 2) && horse.is_some() == (index == 2), "{file} 骑乘动作不完整");
        let home = Transform::from_xyz(x, village.height(x, z), z).with_rotation(Quat::from_rotation_y(angle)).with_scale(Vec3::new(size, size, -size));
        let root = commands.spawn((Name::new(file), Visibility::Inherited, home)).id();
        let joints = skin::skeleton(&mut commands, root, &actor.nodes, |_| ()).unwrap();
        info!("{file} 骨骼 {}，分件 {}，待机 {} 秒", joints.len(), actor.parts.len(), actor.idle.duration);
        for part in actor.parts {
            let color = model_texture(&server, village.art(&part.texture), true);
            let spec = part.spec.as_ref().map(|s| model_texture(&server, s.clone(), false));
            let clothing = matches!(part.slot.as_str(), "body" | "hand" | "leg" | "foot") && part.texture != "hero_00_fe_leg.png";
            let material = surfaces.add(Surface::actor(color, spec, None, 0.5, clothing));
            let mesh = part.prepare(&mut meshes, &mut poses).unwrap().attach(&mut commands, root, &joints, material).unwrap();
            commands.entity(mesh).insert(bevy_mmo_kit::lod::ActorMesh);
        }
        commands.entity(root).insert(Pose { index, home, ride, horse, run: actor.run, nodes: actor.nodes, joints, idle: actor.idle });
    }
}

/// 马和骑手共用步态相位。用本帧马的局部骨骼求鞍点，骑手根节点不受前一帧延迟。
pub fn animate(
    time: Res<Time>,
    tour: Res<crate::tour::Tour>,
    view: Option<Res<bevy_mmo_kit::lod::LodView>>,
    mut actors: Query<(&Pose, &mut Transform)>,
    mut joints: Query<&mut Transform, Without<Pose>>,
    mut stride: ResMut<Stride>,
) {
    let mut seat = Vec3::ZERO;
    let mut phase = 0.;
    let mut idle = 0.;
    stride.0 = None;
    // 先更新马，再更新两个人，不能依赖 ECS 的遍历顺序。
    for horse_pass in [true, false] {
        for (actor, mut root) in &mut actors {
            if actor.horse.is_some() != horse_pass {
                continue;
            }
            let rider = actor.index == (tour.runner ^ usize::from(tour.riding));
            let active = tour.on_road && (rider || (tour.riding && horse_pass));
            let mounted = active && tour.riding;
            let (stand, run) = if mounted && rider {
                let (a, b) = actor.ride.as_ref().unwrap();
                (a, b)
            } else {
                (&actor.idle, &actor.run)
            };
            let mut pose = actor.home;
            let mut clock = time.elapsed_secs() % stand.duration;
            if active {
                pose = Transform::from_translation(tour.position).with_rotation(Quat::from_rotation_y(tour.yaw)).with_scale(Vec3::new(1., 1., -1.));
                if let Some((_, speed, playback)) = actor.horse {
                    phase = (tour.distance * playback / (speed * run.duration)).fract();
                    idle = (time.elapsed_secs() * playback / stand.duration).fract();
                } else if mounted {
                    pose.translation = pose.transform_point(seat);
                } else {
                    phase = (tour.distance / (crate::route::SPEED * run.duration)).fract();
                }
                if mounted {
                    clock = idle * stand.duration;
                }
                if !tour.paused && tour.weight > 0.2 {
                    stride.0 = Some(phase);
                }
            }
            let motion = bevy_mmo_kit::motion::Crossfade { current: (run, phase * run.duration), previous: (stand, clock), weight: if active { tour.weight } else { 0. } };
            if mounted && let Some((saddle, ..)) = actor.horse {
                seat = bevy_mmo_kit::trail::joint_position(saddle, &actor.nodes, |i| motion.pose(i, &actor.nodes[i]));
            }
            root.set_if_neq(pose);
            // 跟拍对象、骑手和鞍点始终逐帧同步，村口远处待机人物按距离采样。
            if !active && view.as_ref().is_some_and(|v| !v.sample(&time, pose.translation, actor.index as u64)) {
                continue;
            }
            for (i, (bone, &joint)) in actor.nodes.iter().zip(&actor.joints).enumerate() {
                joints.get_mut(joint).unwrap().set_if_neq(motion.pose(i, bone));
            }
        }
    }
}

#[derive(Default, Resource)]
pub struct Stride(pub Option<f32>);

#[test]
fn unarmed_hands_swing_opposite_the_leg_on_the_same_side() {
    // 模型导出时按原版骨架顺序存储。锁住两侧手腕与脚的实际动作，防止重新带入持械轨道。
    for (file, wrists) in [("man.msgpack", [50, 72]), ("woman.msgpack", [52, 76])] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join(file);
        let actor: Actor = rmp_serde::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let run = actor.run;
        run.validate(&actor.nodes).unwrap();
        for (wrist, foot) in wrists.into_iter().zip([24, 29]) {
            let samples: Vec<_> = (0..32)
                .map(|frame| {
                    let t = run.duration * frame as f32 / 32.;
                    let mut world: Vec<Mat4> = Vec::new();
                    for (node, track) in actor.nodes.iter().zip(&run.tracks) {
                        let parent = node.parent.map_or(Mat4::IDENTITY, |i| world[i]);
                        world.push(parent * track.pose(t, node).to_matrix());
                    }
                    Vec2::new(world[wrist].w_axis.z, world[foot].w_axis.z)
                })
                .collect();
            let center = samples.iter().copied().sum::<Vec2>() / samples.len() as f32;
            let mut spread = Vec2::ZERO;
            let mut covariance = 0.;
            for v in samples {
                let d = v - center;
                spread += d * d;
                covariance += d.x * d.y;
            }
            let correlation = covariance / (spread.x * spread.y).sqrt();
            assert!(spread.x > 0.20 && correlation < -0.75, "{file} 手腕 {wrist} 摆幅不足或与同侧腿同向，离差平方和 {}，相关系数 {correlation}", spread.x);
        }
    }
}

pub fn vegetation(
    time: Res<Time>,
    tour: Res<crate::tour::Tour>,
    actors: Query<(Entity, &Pose, &Transform)>,
    mut grass: ResMut<Assets<bevy_mmo_kit::grass::Grass>>,
    camera: Single<&Transform, With<bevy_mmo_kit::view::MainCamera>>,
    mut contacts: Local<bevy_mmo_kit::grass::Contacts>,
) {
    let bodies = actors.iter().filter_map(|(entity, actor, pose)| {
        if tour.riding && actor.index == (tour.runner ^ 1) {
            return None;
        }
        Some(bevy_mmo_kit::grass::Contact { entity, feet: pose.translation, forward: pose.forward().xz(), mounted: actor.horse.is_some() })
    });
    let center = if tour.on_road { tour.position } else { actors.iter().next().unwrap().2.translation };
    if tour.on_road {
        contacts.protect_view(camera.translation, tour.riding);
    }
    contacts.update(&mut grass, time.delta_secs(), center, bodies);
}
