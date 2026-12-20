use super::*;
use bevy::camera::visibility::VisibleMeshEntities;

#[test]
fn frustum_keeps_all_receivers_and_offscreen_casters() {
    let proj = PerspectiveProjection::default();
    for near in [0., 16.] {
        let corners = proj.get_frustum_corners(-near, -40.);
        for sun in [Vec3A::Y, Vec3A::Z, Vec3A::new(1., 2., 3.).normalize()] {
            let footprint = Footprint::new(corners, sun, 1.);
            for p in corners {
                for d in [0., 100., 1000.] {
                    let center = p + sun * d;
                    assert!(footprint.intersects(&Aabb { center, half_extents: Vec3A::splat(0.01) }));
                }
            }
        }
    }
}

#[test]
fn projection_keeps_touching_bounds_and_rejects_separated_bounds() {
    let corners = PerspectiveProjection::default().get_frustum_corners(-1., -40.);
    let footprint = Footprint::new(corners, Vec3A::Y, 2.);
    let bbox = |z| Aabb { center: Vec3A::new(0., 50., z), half_extents: Vec3A::ONE };
    assert!(footprint.intersects(&bbox(-43.)));
    assert!(!footprint.intersects(&bbox(-44.)));
}

#[test]
fn each_view_and_cascade_requires_both_members() {
    let mut app = App::new();
    app.insert_resource(Mode(1)).add_systems(Update, select);
    let world = app.world_mut();
    let proxy = world.spawn(ViewVisibility::default()).id();
    let mut member = || world.spawn(Member { target: proxy }).id();
    let a = member();
    let b = member();
    let other = world.spawn_empty().id();
    let view = |mut ids: Vec<Entity>| {
        let mut v = VisibleEntities::default();
        ids.sort_unstable();
        *v.get_mut(TypeId::of::<Mesh3d>()) = ids;
        (Projection::Perspective(default()), Camera::default(), GlobalTransform::default(), v)
    };
    let main = world.spawn(view(vec![a, b, other])).id();
    let reflected = world.spawn(view(vec![b])).id();
    let mut lists = CascadesVisibleEntities::default();
    let mut levels = vec![VisibleMeshEntities::default(); 3];
    levels[0].entities = vec![a];
    levels[1].entities = vec![a, b];
    levels[2].entities = vec![b];
    lists.entities.insert(main, levels);
    let mut cascades = Cascades::default();
    cascades.cascades.insert(main, vec![default(); 3]);
    let light = world.spawn((DirectionalLight::default(), lists, cascades)).id();
    app.update();
    let world = app.world();
    let read = |id| world.get::<VisibleEntities>(id).unwrap().get(TypeId::of::<Mesh3d>());
    let mut expected = [proxy, other];
    expected.sort_unstable();
    assert_eq!(read(main), expected);
    assert_eq!(read(reflected), [b]);
    let actual = &world.get::<CascadesVisibleEntities>(light).unwrap().entities[&main];
    assert_eq!(actual[0].entities, [a]);
    assert_eq!(actual[1].entities, [proxy]);
    assert_eq!(actual[2].entities, [b]);
    assert!(world.get::<ViewVisibility>(proxy).unwrap().get());
}

#[test]
fn a_pair_preserves_indices_material_and_original_bounds() {
    let mut app = App::new();
    app.init_resource::<Mode>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, prepare::<StandardMaterial>);
    let w = app.world_mut();
    let mat = w.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    let other = w.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    let cube = Mesh::from(Cuboid::default());
    let n = cube.count_vertices();
    let mesh = w.resource_mut::<Assets<Mesh>>().add(cube);
    let mut add = |m| w.spawn((Landscape, Mesh3d(mesh.clone()), MeshMaterial3d(m))).id();
    let a = add(mat.clone());
    let b = add(mat.clone());
    let c = add(other);
    let d = add(mat.clone());
    let e = add(mat.clone());
    w.entity_mut(d).insert(MovingGate(7));
    w.entity_mut(e).insert(NotShadowCaster);
    app.update();
    let w = app.world_mut();
    let proxy = w.get::<Member>(a).unwrap().target;
    assert_eq!(w.get::<Member>(b).unwrap().target, proxy);
    for id in [c, d, e] {
        assert!(w.get::<Member>(id).is_none());
    }
    assert_eq!(w.get::<Visibility>(proxy), Some(&Visibility::Hidden));
    assert_eq!(w.get::<MeshMaterial3d<StandardMaterial>>(proxy).unwrap().0, mat);
    let meshes = w.resource::<Assets<Mesh>>();
    let merged = meshes.get(&w.get::<Mesh3d>(proxy).unwrap().0).unwrap();
    let original = meshes.get(&mesh).unwrap();
    let indices = || original.indices().unwrap().iter();
    assert_eq!(merged.count_vertices(), n * 2);
    assert!(merged.indices().unwrap().iter().eq(indices().chain(indices().map(|i| i + n))));
    assert_eq!(original.count_vertices(), n);
    w.despawn(a);
    w.despawn(b);
    assert!(w.get_entity(proxy).is_err());
}

#[test]
fn clipping_only_changes_the_relevant_cascade() {
    let mut app = App::new();
    app.insert_resource(Mode(2)).add_systems(Update, select);
    let world = app.world_mut();
    let material = MeshMaterial3d::<StandardMaterial>::default();
    let mut add = |x| {
        world
            .spawn((
                Landscape,
                MeshMaterial3d::<Surface>::default(),
                GlobalTransform::IDENTITY,
                Aabb { center: Vec3A::new(x, 0., -5.), half_extents: Vec3A::ONE },
            ))
            .id()
    };
    let outside = add(1000.);
    let inside = add(0.);
    let actor = world.spawn((material, Aabb { center: Vec3A::new(1000., 0., 0.), half_extents: Vec3A::ONE })).id();
    let mut ids = vec![inside, outside, actor];
    ids.sort_unstable();
    let mut visible = VisibleEntities::default();
    *visible.get_mut(TypeId::of::<Mesh3d>()) = ids.clone();
    let main =
        world.spawn((Projection::Perspective(default()), Camera::default(), GlobalTransform::default(), visible)).id();
    let mut lists = CascadesVisibleEntities::default();
    let mut level = VisibleMeshEntities::default();
    level.entities = ids.clone();
    lists.entities.insert(main, vec![level]);
    let mut cascades = Cascades::default();
    cascades.cascades.insert(main, vec![default()]);
    let light = world.spawn((DirectionalLight::default(), lists, cascades)).id();
    app.update();
    let w = app.world();
    assert_eq!(w.get::<VisibleEntities>(main).unwrap().get(TypeId::of::<Mesh3d>()), ids);
    ids.retain(|&e| e != outside);
    assert_eq!(w.get::<CascadesVisibleEntities>(light).unwrap().entities[&main][0].entities, ids);
}
