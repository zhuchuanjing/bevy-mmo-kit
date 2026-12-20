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
}

#[derive(Component)]
pub struct Pose {
    nodes: Vec<Bone>,
    joints: Vec<Entity>,
    idle: Clip,
}

pub fn spawn(
    mut commands: Commands,
    village: Res<Village>,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut surfaces: ResMut<Assets<Surface>>,
    mut poses: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    for (file, x, z, angle, size) in [("man.msgpack", 527.65, -77., -2.78, 1.), ("woman.msgpack", 529., -76.8, 2.94, 1.), ("pony.msgpack", 530.55, -77.4, 2.05, 0.73)] {
        let actor: Actor = rmp_serde::from_slice(&village.read(file)).unwrap();
        actor.idle.validate(&actor.nodes).unwrap();
        assert!(actor.idle.duration > 0., "{file} 待机动作时长为零");
        let root = commands
            .spawn((
                Name::new(file),
                Visibility::Inherited,
                Transform::from_xyz(x, village.height(x, z), z).with_rotation(Quat::from_rotation_y(angle)).with_scale(Vec3::new(size, size, -size)),
            ))
            .id();
        let joints = skin::skeleton(&mut commands, root, &actor.nodes, |_| ()).unwrap();
        info!("{file} 骨骼 {}，分件 {}，待机 {} 秒", joints.len(), actor.parts.len(), actor.idle.duration);
        for part in actor.parts {
            let color = model_texture(&server, village.art(&part.texture), true);
            let spec = part.spec.as_ref().map(|s| model_texture(&server, s.clone(), false));
            let clothing = matches!(part.slot.as_str(), "body" | "hand" | "leg" | "foot") && part.texture != "hero_00_fe_leg.png";
            let material = surfaces.add(Surface::actor(color, spec, None, 0.5, clothing));
            part.prepare(&mut meshes, &mut poses).unwrap().attach(&mut commands, root, &joints, material).unwrap();
        }
        commands.entity(root).insert(Pose { nodes: actor.nodes, joints, idle: actor.idle });
    }
}

pub fn animate(time: Res<Time>, actors: Query<&Pose>, mut joints: Query<&mut Transform>) {
    for actor in &actors {
        let t = time.elapsed_secs() % actor.idle.duration;
        for ((bone, track), &joint) in actor.nodes.iter().zip(&actor.idle.tracks).zip(&actor.joints) {
            *joints.get_mut(joint).unwrap() = track.pose(t, bone);
        }
    }
}
