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
    run: Option<Clip>,
}

#[derive(Component)]
pub struct Pose {
    index: usize,
    home: Transform,
    nodes: Vec<Bone>,
    joints: Vec<Entity>,
    idle: Clip,
    run: Option<Clip>,
}

pub fn spawn(
    mut commands: Commands,
    village: Res<Village>,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut poses: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    for (index, (file, x, z, angle, size)) in
        [("man.msgpack", 527.65, -77., -2.78, 1.), ("woman.msgpack", 529., -76.8, 2.94, 1.), ("pony.msgpack", 530.55, -77.4, 2.05, 0.73)].into_iter().enumerate()
    {
        let actor: Actor = rmp_serde::from_slice(&village.read(file)).unwrap();
        actor.idle.validate(&actor.nodes).unwrap();
        assert!(actor.idle.duration > 0., "{file} 待机动作时长为零");
        if let Some(run) = &actor.run {
            run.validate(&actor.nodes).unwrap();
            assert!(run.duration > 0.);
        }
        assert_eq!(actor.run.is_some(), index < 2, "{file} 跑步动作缺失或多余");
        let home = Transform::from_xyz(x, village.height(x, z), z).with_rotation(Quat::from_rotation_y(angle)).with_scale(Vec3::new(size, size, -size));
        let root = commands.spawn((Name::new(file), Visibility::Inherited, home)).id();
        let joints = skin::skeleton(&mut commands, root, &actor.nodes, |_| ()).unwrap();
        info!("{file} 骨骼 {}，分件 {}，待机 {} 秒", joints.len(), actor.parts.len(), actor.idle.duration);
        for part in actor.parts {
            let color = model_texture(&server, village.art(&part.texture), true);
            let spec = part.spec.as_ref().map(|s| model_texture(&server, s.clone(), false));
            let clothing = matches!(part.slot.as_str(), "body" | "hand" | "leg" | "foot") && part.texture != "hero_00_fe_leg.png";
            let material = surfaces.add(Surface::actor(color, spec, None, 0.5, clothing));
            part.prepare(&mut meshes, &mut poses).unwrap().attach(&mut commands, root, &joints, material).unwrap();
        }
        commands.entity(root).insert(Pose { index, home, run: actor.run, nodes: actor.nodes, joints, idle: actor.idle });
    }
}

pub fn animate(time: Res<Time>, tour: Res<crate::tour::Tour>, mut actors: Query<(&Pose, &mut Transform)>, mut joints: Query<&mut Transform, Without<Pose>>) {
    for (actor, mut root) in &mut actors {
        let active = tour.on_road && actor.index == tour.runner;
        let mut pose = actor.home;
        let idle_time = time.elapsed_secs() % actor.idle.duration;
        let mut motion = bevy_mmo_kit::motion::Crossfade { current: (&actor.idle, idle_time), previous: (&actor.idle, idle_time), weight: 1. };
        if active {
            let run = actor.run.as_ref().unwrap();
            pose.translation = tour.position;
            pose.rotation = Quat::from_rotation_y(tour.yaw);
            motion.current = (run, (tour.distance / crate::route::SPEED) % run.duration);
            motion.weight = tour.weight;
        }
        root.set_if_neq(pose);
        for (i, (bone, &joint)) in actor.nodes.iter().zip(&actor.joints).enumerate() {
            *joints.get_mut(joint).unwrap() = motion.pose(i, bone);
        }
    }
}
