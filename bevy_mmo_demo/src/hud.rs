//! 巡游中的实玩镜头。只展示离线场景能够确定的状态，不接账号、任务结算或战斗。
use crate::{route::Walk, tour::Tour, village::Village};
use bevy::prelude::*;
use bevy_mmo_kit::{
    environment::EnvironmentFrame,
    ui::{Box2d, at},
};
use serde::Deserialize;
use std::collections::HashMap;

const GOLD: Color = Color::srgb_u8(255, 225, 140);
const LIGHT: Color = Color::srgb_u8(255, 247, 221);
const NAMES: [&str; 2] = ["云骁", "青鸾"];

#[derive(Deserialize)]
struct Layout {
    rects: HashMap<String, Box2d>,
    labels: [[[String; 2]; 11]; 2],
}

#[derive(Resource)]
pub struct Hud {
    root: Entity,
    heads: [Handle<Image>; 2],
    labels: [[[String; 2]; 11]; 2],
    portrait: Entity,
    radar: Entity,
    player: Entity,
    dots: Vec<Entity>,
    name: Entity,
    coords: Entity,
    hp: Entity,
    mp: Entity,
    time: Entity,
    title: Entity,
    goal: Entity,
    alpha: f32,
    actor: usize,
    location: IVec2,
    target: (usize, usize, i32),
    clock: Option<(u64, [&'static str; 3])>,
    mode: Mode,
}

#[derive(Default, Eq, PartialEq)]
enum Mode {
    Auto,
    #[default]
    Always,
    Hidden,
}

#[derive(Component)]
pub struct Ink(f32);

fn caption(commands: &mut Commands, parent: Entity, rect: Box2d, value: &str, size: f32, tint: Color) -> Entity {
    let region = commands.spawn((ChildOf(parent), at(rect), Pickable::IGNORE)).id();
    commands
        .spawn((
            ChildOf(region),
            Text::new(value),
            system_text(size),
            TextColor(tint),
            TextLayout::no_wrap(),
            TextShadow { offset: Vec2::ONE, color: Color::BLACK },
            Ink(1.),
            Pickable::IGNORE,
        ))
        .id()
}

pub fn system_text(size: f32) -> TextFont {
    let font = FontSource::families(
        "PingFang SC, Microsoft YaHei UI, Microsoft YaHei, Noto Sans CJK SC, Noto Sans SC, Source Han Sans SC, WenQuanYi Micro Hei, Heiti SC, SimHei, sans-serif",
    );
    TextFont { font, font_size: FontSize::Px(size), ..default() }
}

fn sprite(commands: &mut Commands, parent: Entity, rect: Box2d, image: Handle<Image>) -> Entity {
    commands.spawn((ChildOf(parent), at(rect), ImageNode::new(image), Ink(1.), Pickable::IGNORE)).id()
}

pub fn setup(mut commands: Commands, village: Res<Village>, server: Res<AssetServer>) {
    let Layout { rects: r, labels } = serde_json::from_slice(&village.read("hud.json")).expect("卧龙村界面清单损坏");
    let load = |name: &str| server.load::<Image>(village.art(name));
    let root = commands
        .spawn((
            Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, justify_content: JustifyContent::Center, ..default() },
            Visibility::Hidden,
            Pickable::IGNORE,
        ))
        .id();
    let head = commands.spawn((ChildOf(root), at([8., 10., 280., 140.]))).id();
    sprite(&mut commands, head, r["hp"], load("NewMain_C1"));
    sprite(&mut commands, head, r["mp"], load("NewMain_C2"));
    commands.spawn((ChildOf(head), at(r["name"]), BackgroundColor(Color::srgb_u8(26, 11, 3)), Ink(0.89)));
    sprite(&mut commands, head, r["backGroud"], load("NewMain_A1"));
    let heads = [load("MaleHead_Big_0"), load("FemaleHead_Big_0")];
    let portrait = sprite(&mut commands, head, r["head"], heads[0].clone());
    let name = caption(&mut commands, head, r["name"], "", 15., LIGHT);
    let hp = caption(&mut commands, head, r["hpText"], "", 12., Color::WHITE);
    let mp = caption(&mut commands, head, r["mpText"], "", 12., Color::WHITE);
    caption(&mut commands, head, r["level"], "1", 14., GOLD);

    let map = commands.spawn((ChildOf(root), Node { left: Val::Auto, right: px(8), ..at([0., 8., 200., 192.]) })).id();
    let radar = commands.spawn((ChildOf(map), Node { border_radius: BorderRadius::MAX, ..at([21., 23., 160., 160.]) }, ImageNode::new(load("small")), Ink(1.))).id();
    let icons = load("elements");
    let dots = (0..6)
        .map(|_| commands.spawn((ChildOf(map), at([0., 0., 9., 9.]), ImageNode { rect: Some(Rect::new(0., 0., 9., 9.)), ..ImageNode::new(icons.clone()) }, Ink(1.))).id())
        .collect();
    // 沿用经典版罗盘的切片范围，保留玻璃反光，把原图中的方位字换成系统字。
    let compass = load("SmallMap");
    for [x, y, w, h, u, span] in
        [[0., 0., 200., 25., 0., 200.], [0., 25., 91., 12., 0., 91.], [91., 25., 19., 12., 90., 1.], [110., 25., 90., 12., 110., 90.], [0., 37., 200., 155., 0., 200.]]
    {
        let tile = ImageNode { image_mode: NodeImageMode::Stretch, rect: Some(Rect::new(u, y, u + span, y + h)), ..ImageNode::new(compass.clone()) };
        commands.spawn((ChildOf(map), at([x, y, w, h]), tile, Ink(1.)));
    }
    caption(&mut commands, map, [0., 22., 200., 17.], "北", 14., GOLD);
    let player = sprite(&mut commands, map, [0., 0., 17., 24.], load("player"));
    let coords = caption(&mut commands, map, r["labelXY"], "", 11., LIGHT);
    caption(&mut commands, map, r["labelMapName"], "卧龙村", 14., GOLD);
    let conditions = commands
        .spawn((
            ChildOf(root),
            Node { top: px(13), width: px(210), height: px(26), border_radius: BorderRadius::all(px(3)), ..default() },
            BackgroundColor(Color::BLACK),
            Ink(0.52),
        ))
        .id();
    let time = caption(&mut commands, conditions, [0., 0., 210., 26.], "", 15., GOLD);
    let tracker =
        commands.spawn((ChildOf(map), Node { border_radius: BorderRadius::all(px(4)), ..at([7., 201., 186., 78.]) }, BackgroundColor(Color::srgb_u8(13, 10, 7)), Ink(0.56))).id();
    commands.spawn((ChildOf(tracker), at([0., 0., 186., 22.]), BackgroundColor(Color::BLACK), Ink(0.31)));
    caption(&mut commands, tracker, [0., 0., 186., 22.], "任务追踪", 15., GOLD);
    let title = caption(&mut commands, tracker, [0., 25., 186., 22.], "", 15., LIGHT);
    let goal = caption(&mut commands, tracker, [0., 48., 186., 22.], "", 14., Color::srgb_u8(182, 252, 123));
    commands.insert_resource(Hud {
        root,
        heads,
        labels,
        portrait,
        radar,
        player,
        dots,
        name,
        coords,
        hp,
        mp,
        time,
        title,
        goal,
        alpha: 0.,
        actor: usize::MAX,
        location: IVec2::MIN,
        target: (usize::MAX, 0, 0),
        clock: None,
        mode: Mode::default(),
    });
}

fn pixels(point: Vec2) -> Vec2 {
    Vec2::new(point.x, 900. - point.y) * (1024. / 900.)
}

fn radar_view(position: Vec2) -> Rect {
    let origin = (pixels(position) - Vec2::splat(80.)).clamp(Vec2::ZERO, Vec2::splat(864.));
    Rect::from_corners(origin, origin + Vec2::splat(160.))
}

fn weather_words(weather: Vec4) -> [&'static str; 3] {
    let [cloud, rain, fog, snow] = weather.to_array();
    let sky = if cloud >= 0.7 {
        "阴"
    } else if cloud >= 0.25 {
        "多云"
    } else {
        "晴"
    };
    let precipitation = if rain > 0. && snow > 0. {
        "雨夹雪"
    } else if snow >= 0.6 {
        "大雪"
    } else if snow > 0. {
        "小雪"
    } else if rain >= 0.9 {
        "暴雨"
    } else if rain >= 0.6 {
        "大雨"
    } else if rain > 0. {
        "小雨"
    } else {
        ""
    };
    let fog = if fog >= 0.6 {
        "浓雾"
    } else if fog >= 0.2 {
        "薄雾"
    } else {
        ""
    };
    [sky, precipitation, fog]
}

pub fn update(
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window>,
    mut scale: ResMut<UiScale>,
    tour: Res<Tour>,
    walk: Res<Walk>,
    sky: Res<EnvironmentFrame>,
    mut hud: ResMut<Hud>,
    mut visibility: Query<&mut Visibility>,
    mut text: Query<&mut Text>,
    mut ink: Query<(&Ink, Option<&mut ImageNode>, &mut BackgroundColor, Option<(&mut TextColor, &mut TextShadow)>)>,
    mut markers: Query<&mut UiTransform>,
) {
    let hud = &mut *hud;
    let zoom = (window.width() / 1024.).min(window.height() / 640.).clamp(0.5, 1.5);
    if scale.0 != zoom {
        scale.0 = zoom;
    }
    if keys.just_pressed(KeyCode::KeyU) {
        hud.mode = match hud.mode {
            Mode::Auto => Mode::Always,
            Mode::Always => Mode::Hidden,
            Mode::Hidden => Mode::Auto,
        };
    }
    let alpha = match hud.mode {
        Mode::Auto => tour.hud,
        Mode::Always => 1.,
        Mode::Hidden => 0.,
    };
    if alpha != hud.alpha {
        visibility.get_mut(hud.root).unwrap().set_if_neq(if alpha > 0. { Visibility::Inherited } else { Visibility::Hidden });
        if alpha > 0. {
            for (base, image, mut bg, label) in &mut ink {
                let a = base.0 * alpha;
                if let Some(mut image) = image {
                    image.color.set_alpha(a);
                } else if let Some((mut color, mut shadow)) = label {
                    color.0.set_alpha(a);
                    shadow.color.set_alpha(a);
                } else {
                    // 每个 Node 都带透明背景。只有独立底板随镜头淡入，图片和字形保留透明区域。
                    bg.0.set_alpha(a);
                }
            }
        }
        hud.alpha = alpha;
    }
    if alpha == 0. {
        return;
    }

    // 角色在师门换人，职业线仍沿用本轮起点。数值是原表 1 级、未战斗的演示状态。
    let actor = tour.runner ^ usize::from(tour.riding);
    if actor != hud.actor {
        ink.get_mut(hud.portrait).unwrap().1.unwrap().image = hud.heads[actor].clone();
        text.get_mut(hud.name).unwrap().0 = NAMES[actor].into();
        hud.actor = actor;
    }
    let path = if tour.riding { &walk.rides[tour.runner] } else { &walk.paths[tour.runner] };
    let pos = tour.position.xz() * vec2(1., -1.);
    let crop = radar_view(pos);
    let origin = vec2(21., 23.) - crop.min;
    let mut radar = ink.get_mut(hud.radar).unwrap().1.unwrap();
    if radar.rect != Some(crop) {
        radar.rect = Some(crop);
    }
    // 只移动图标，不让整棵界面树随人物每帧重排。
    let p = pixels(pos) + origin;
    markers.get_mut(hud.player).unwrap().set_if_neq(UiTransform { translation: Val2::new(px(p.x - 8.5), px(p.y - 12.)), rotation: Rot2::radians(-tour.yaw), ..default() });
    for (i, &id) in hud.dots.iter().enumerate() {
        let center = path.stops.get(i).map(|(_, point)| pixels(*point) - crop.min).filter(|p| p.distance_squared(Vec2::splat(80.)) < 68. * 68.);
        visibility.get_mut(id).unwrap().set_if_neq(if center.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        if let Some(center) = center {
            let offset = Val2::new(px(21. + center.x - 4.5), px(23. + center.y - 4.5));
            markers.get_mut(id).unwrap().set_if_neq(UiTransform::from_translation(offset));
        }
    }
    let location = pos.as_ivec2();
    if location != hud.location {
        text.get_mut(hud.coords).unwrap().0 = format!("{},{}", location.x, location.y);
        hud.location = location;
    }
    if let Some(frame) = sky.0 {
        let minutes = frame.game_seconds as u64 / 60 % 1440;
        let words = weather_words(frame.weather);
        if hud.clock != Some((minutes, words)) {
            let description = words.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("、");
            text.get_mut(hud.time).unwrap().0 = format!("{:02}:{:02}  ·  {description}", minutes / 60, minutes % 60);
            hud.clock = Some((minutes, words));
        }
    }
    let stop = path.destination(tour.distance);
    let goal = stop + if tour.riding { 5 } else { 0 };
    let left = (path.stops[stop].0 - tour.distance).ceil() as i32;
    if hud.target != (tour.runner, goal, left) {
        let [quest, npc] = &hud.labels[tour.runner][goal];
        if hud.target.0 != tour.runner {
            text.get_mut(hud.hp).unwrap().0 = ["200 / 200", "160 / 160"][tour.runner].into();
            text.get_mut(hud.mp).unwrap().0 = ["80 / 80", "100 / 100"][tour.runner].into();
        }
        if hud.target.0 != tour.runner || hud.target.1 != goal {
            text.get_mut(hud.title).unwrap().0 = quest.clone();
        }
        text.get_mut(hud.goal).unwrap().0 = if left > 0 { format!("寻找{npc}   {left}米") } else { format!("已到达  {npc}") };
        hud.target = (tour.runner, goal, left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_and_route_match_the_current_village() {
        let scene = Village::from_assets(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"), "astc");
        let walk = Walk::load(&scene);
        let layout: Layout = serde_json::from_slice(&scene.read("hud.json")).unwrap();
        for (i, path) in walk.paths.iter().enumerate() {
            let ride = &walk.rides[i];
            assert_eq!(path.stops.len(), 5);
            assert_eq!(ride.stops.len(), 6);
            assert_eq!(path.stops[4].1, ride.stops[2].1);
            assert_eq!(layout.labels[i][4][1], layout.labels[i][7][1]);
            for road in [path, ride] {
                let mut from = 0.;
                for (j, &(arrival, goal)) in road.stops.iter().enumerate() {
                    assert!(arrival > from);
                    assert_eq!(road.destination((arrival + from) * 0.5), j);
                    assert!(road.at(arrival).distance(goal) <= 3.1);
                    from = arrival;
                }
                assert_eq!(road.destination(road.length), road.stops.len() - 1);
                for metre in 0..=road.length as usize {
                    let p = road.at(metre as f32);
                    let view = radar_view(p);
                    assert!(view.min.min_element() >= 0. && view.max.max_element() <= 1024.);
                    assert!((pixels(p) - view.center()).length() < 68.);
                }
            }
        }
    }

    #[test]
    fn hud_follows_the_runner_and_rider_and_can_be_hidden() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let scene = Village::from_assets(root.clone(), "astc");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin { file_path: root.to_string_lossy().into_owned(), ..default() }, ImagePlugin::default()))
            .init_resource::<UiScale>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<EnvironmentFrame>()
            .init_resource::<Tour>()
            .insert_resource(Walk::load(&scene))
            .insert_resource(scene)
            .add_systems(Startup, setup)
            .add_systems(Update, update);
        app.world_mut().spawn(Window::default());
        app.update();
        let root = app.world().resource::<Hud>().root;
        let visible = |app: &App| app.world().get::<Visibility>(root) != Some(&Visibility::Hidden);
        assert!(visible(&app));
        let hud = app.world().resource::<Hud>();
        assert_eq!(app.world().get::<Text>(hud.name).unwrap().0, NAMES[0]);
        assert!(app.world().get::<Text>(hud.goal).unwrap().0.contains("水镜先生"));
        for runner in 0..2 {
            for riding in [false, true] {
                let walk = app.world().resource::<Walk>();
                let path = if riding { &walk.rides[runner] } else { &walk.paths[runner] };
                let position = walk.position(path.at(0.));
                *app.world_mut().resource_mut::<Tour>() = Tour { runner, riding, position, hud: 1., on_road: true, ..default() };
                app.update();
                let hud = app.world().resource::<Hud>();
                assert!(visible(&app));
                for node in [hud.portrait, hud.radar, hud.name, hud.goal] {
                    assert_eq!(app.world().get::<BackgroundColor>(node).unwrap().0.alpha(), 0.);
                }
                assert_eq!(app.world().get::<Text>(hud.name).unwrap().0, NAMES[runner ^ usize::from(riding)]);
                assert!(app.world().get::<Text>(hud.goal).unwrap().0.contains(if riding { "许劭" } else { "水镜先生" }));
            }
        }
        for (auto, expected) in [(1., false), (0., false), (0., true)] {
            app.world_mut().resource_mut::<Tour>().hud = auto;
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::KeyU);
            app.update();
            assert_eq!(visible(&app), expected);
        }
    }
}
