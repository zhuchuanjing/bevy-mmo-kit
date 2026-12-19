//! 界面布局辅助：局部坐标矩形、绝对定位节点、命名控件与输入状态查询。
use bevy::{
    input_focus::{AcquireFocus, FocusCause, InputFocus},
    picking::hover::Hovered,
    prelude::*,
    text::LineHeight,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::{Button, TextInput},
};
use serde::Deserialize;

/// 以像素计的局部坐标矩形：左、上、宽、高。
pub type Box2d = [f32; 4];

/// 布局清单里的一个命名控件。
#[derive(Deserialize)]
pub struct Widget {
    pub rect: Box2d,
    pub face: String,
}

/// 按局部坐标生成绝对定位并居中的节点。
pub fn at([x, y, w, h]: Box2d) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(x),
        top: px(y),
        width: px(w),
        height: px(h),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }
}

/// 焦点是否落在文本输入框里。
pub fn typing(focus: &InputFocus, fields: &Query<(), With<TextInput>>) -> bool {
    focus.get().is_some_and(|id| fields.contains(id))
}

/// 在 Bevy 0.20 中让点按文字输入框获得焦点，同时保留原有键盘导航顺序。
pub struct TextInputFocusPlugin;

impl Plugin for TextInputFocusPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(acquire_text_input_focus);
    }
}

fn acquire_text_input_focus(
    mut request: On<AcquireFocus>,
    fields: Query<(), (With<TextInput>, Without<InteractionDisabled>)>,
    mut focus: ResMut<InputFocus>,
) {
    let entity = request.focused_entity;
    if fields.contains(entity) {
        request.propagate(false);
        if focus.get() != Some(entity) {
            focus.set(entity, FocusCause::Navigated);
        }
    }
}

#[test]
fn pointer_focus_moves_between_text_input_and_background() {
    use bevy::{input_focus::InputFocusPlugin, window::Window};

    let mut app = App::new();
    app.add_plugins((InputFocusPlugin, TextInputFocusPlugin));
    let world = app.world_mut();
    let window = world.spawn(Window::default()).id();
    let text = world.spawn(TextInput).id();
    let background = world.spawn(ChildOf(window)).id();
    let disabled = world.spawn((TextInput, InteractionDisabled, ChildOf(window))).id();

    world.trigger(AcquireFocus { focused_entity: text, window });
    assert_eq!(world.resource::<InputFocus>().get(), Some(text));
    world.trigger(AcquireFocus { focused_entity: background, window });
    assert_eq!(world.resource::<InputFocus>().get(), None);
    world.trigger(AcquireFocus { focused_entity: disabled, window });
    assert_eq!(world.resource::<InputFocus>().get(), None);
}

/// 没有按钮被悬停或按下时，鼠标归场景镜头使用。
pub fn free_camera(buttons: &Query<(&Hovered, Has<Pressed>), With<Button>>) -> bool {
    buttons.iter().all(|(hover, pressed)| !hover.0 && !pressed)
}

/// 界面基准缩放：窗口尺寸相对设计分辨率的等比系数，取宽高两轴的较小值。
/// 设计分辨率与是否封顶由各游戏决定，这里只做换算。
pub fn fit_scale(viewport: Vec2, base: Vec2) -> f32 {
    (viewport.x / base.x).min(viewport.y / base.y)
}

/// 世界坐标换算成界面逻辑像素：视口像素除以界面缩放。投影失败时返回空。
pub fn anchor(camera: &Camera, view: &GlobalTransform, world: Vec3, scale: f32) -> Option<Vec2> {
    camera.world_to_viewport(view, world).ok().map(|point| point / scale)
}

/// 字号串取开头的数字，解析不出时用给定默认值。
pub fn font_size(raw: &str, fallback: f32) -> f32 {
    raw.trim_start_matches(|c: char| !c.is_ascii_digit())
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(fallback)
}

/// 文本块的排版：区域对齐、是否裁剪、文本布局、行高与阴影。默认居中、不裁剪、行高随字号、无阴影。
pub struct LabelStyle {
    pub justify: JustifyContent,
    pub align: AlignItems,
    pub clip: bool,
    pub layout: TextLayout,
    /// 行高；`None` 时用 Bevy 默认的随字号行高。
    pub line_height: Option<LineHeight>,
    /// 文本阴影；`None` 时不加阴影。
    pub shadow: Option<TextShadow>,
}

impl Default for LabelStyle {
    fn default() -> Self {
        Self {
            justify: JustifyContent::Center,
            align: AlignItems::Center,
            clip: false,
            layout: TextLayout::default(),
            line_height: None,
            shadow: None,
        }
    }
}

/// 文本块：绝对定位的区域节点内放一段文本，区域与文本都不参与拾取。返回文本节点。
pub fn label(
    cmd: &mut Commands,
    parent: Entity,
    rect: Box2d,
    text: impl Into<String>,
    font: &Handle<Font>,
    size: f32,
    tint: Color,
    style: LabelStyle,
) -> Entity {
    let mut node = at(rect);
    node.justify_content = style.justify;
    node.align_items = style.align;
    if style.clip {
        node.overflow = Overflow::clip();
    }
    let region = cmd.spawn((ChildOf(parent), node, Pickable::IGNORE)).id();
    let mut text = cmd.spawn((
        ChildOf(region),
        Text::new(text),
        TextFont { font: font.clone().into(), font_size: FontSize::Px(size), ..default() },
        TextColor(tint),
        style.layout,
        Pickable::IGNORE,
    ));
    if let Some(line_height) = style.line_height {
        text.insert(line_height);
    }
    if let Some(shadow) = style.shadow {
        text.insert(shadow);
    }
    text.id()
}

/// 物品格遮罩：盖住格子的纯色层，不参与拾取。节点几何、边框色与层级由调用方给出。
pub fn cell_shade(cmd: &mut Commands, parent: Entity, node: Node, fill: Color, border: Color, z: Option<i32>) -> Entity {
    let mut shade = cmd.spawn((ChildOf(parent), node, BackgroundColor(fill), BorderColor::all(border), Pickable::IGNORE));
    if let Some(z) = z {
        shade.insert(ZIndex(z));
    }
    shade.id()
}

/// 物品格数量角标：贴在父节点右下角的文本，不参与拾取。字体、字号、颜色与阴影由调用方给出。
pub fn cell_count(
    cmd: &mut Commands,
    parent: Entity,
    text: impl Into<String>,
    font: Option<&Handle<Font>>,
    size: f32,
    tint: Option<Color>,
    shadow: TextShadow,
) -> Entity {
    let mut text_font = TextFont { font_size: FontSize::Px(size), ..default() };
    if let Some(font) = font {
        text_font.font = font.clone().into();
    }
    let mut count = cmd.spawn((
        ChildOf(parent),
        Text::new(text),
        text_font,
        shadow,
        Node { position_type: PositionType::Absolute, right: px(0.), bottom: px(0.), ..default() },
        Pickable::IGNORE,
    ));
    if let Some(tint) = tint {
        count.insert(TextColor(tint));
    }
    count.id()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_places_a_centered_absolute_node() {
        let node = at([1., 2., 3., 4.]);
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.left, px(1.));
        assert_eq!(node.top, px(2.));
        assert_eq!(node.width, px(3.));
        assert_eq!(node.height, px(4.));
        assert_eq!(node.align_items, AlignItems::Center);
        assert_eq!(node.justify_content, JustifyContent::Center);
    }

    #[test]
    fn fit_scale_takes_the_narrower_axis() {
        assert_eq!(fit_scale(Vec2::new(2048., 1440.), Vec2::new(1024., 720.)), 2.);
        assert_eq!(fit_scale(Vec2::new(2048., 720.), Vec2::new(1024., 720.)), 1.);
        assert_eq!(fit_scale(Vec2::new(1024., 1440.), Vec2::new(1024., 720.)), 1.);
        assert_eq!(fit_scale(Vec2::new(800., 600.), Vec2::new(1024., 768.)), 800. / 1024.);
    }

    #[test]
    fn font_size_reads_the_leading_number() {
        assert_eq!(font_size("12px", 14.), 12.);
        assert_eq!(font_size(" 16 ", 14.), 16.);
        assert_eq!(font_size("auto", 14.), 14.);
        assert_eq!(font_size("", 14.), 14.);
    }

    #[test]
    fn label_spawns_a_region_and_a_text_child() {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let font = Handle::<Font>::default();
        let text = {
            let mut commands = Commands::new(&mut queue, &world);
            let parent = commands.spawn_empty().id();
            label(
                &mut commands,
                parent,
                [1., 2., 30., 20.],
                "甲",
                &font,
                12.,
                Color::WHITE,
                LabelStyle {
                    justify: JustifyContent::Start,
                    align: AlignItems::Start,
                    clip: true,
                    layout: TextLayout::no_wrap(),
                    line_height: None,
                    shadow: Some(TextShadow { offset: Vec2::new(1., 1.), color: Color::BLACK }),
                },
            )
        };
        queue.apply(&mut world);
        assert_eq!(world.get::<Text>(text).unwrap().0, "甲");
        assert_eq!(world.get::<TextShadow>(text).unwrap(), &TextShadow { offset: Vec2::new(1., 1.), color: Color::BLACK });
        assert!(matches!(world.get::<TextFont>(text).unwrap().font_size, FontSize::Px(size) if size == 12.));
        let region = world.get::<ChildOf>(text).unwrap().parent();
        let node = world.get::<Node>(region).unwrap();
        assert_eq!(node.left, px(1.));
        assert_eq!(node.justify_content, JustifyContent::Start);
        assert_eq!(node.align_items, AlignItems::Start);
        assert_eq!(node.overflow, Overflow::clip());
        assert!(world.get::<Pickable>(region).is_some());
        assert!(world.get::<Pickable>(text).is_some());
    }

    #[test]
    fn label_keeps_the_default_layout_unless_told_otherwise() {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let font = Handle::<Font>::default();
        let (styled, plain) = {
            let mut commands = Commands::new(&mut queue, &world);
            let parent = commands.spawn_empty().id();
            let styled = label(
                &mut commands,
                parent,
                [0., 0., 40., 30.],
                "甲",
                &font,
                14.,
                Color::WHITE,
                LabelStyle { line_height: Some(LineHeight::Px(15.)), shadow: Some(TextShadow::default()), ..default() },
            );
            let plain = label(&mut commands, parent, [0., 0., 40., 30.], "乙", &font, 14., Color::WHITE, LabelStyle::default());
            (styled, plain)
        };
        queue.apply(&mut world);
        // 给出行高与阴影时照原样写入，阴影值不替换成引擎自己的。
        assert!(matches!(world.get::<LineHeight>(styled).unwrap(), LineHeight::Px(height) if *height == 15.));
        assert_eq!(world.get::<TextShadow>(styled).unwrap(), &TextShadow::default());
        // 不给时保持 Bevy 的必需组件默认值：行高随字号、没有阴影、区域居中不裁剪。
        assert!(matches!(world.get::<LineHeight>(plain).unwrap(), LineHeight::RelativeToFont(scale) if *scale == 1.2));
        assert!(world.get::<TextShadow>(plain).is_none());
        let region = world.get::<ChildOf>(plain).unwrap().parent();
        let node = world.get::<Node>(region).unwrap();
        assert_eq!(node.justify_content, JustifyContent::Center);
        assert_eq!(node.align_items, AlignItems::Center);
        assert_eq!(node.overflow, Overflow::default());
    }

    #[test]
    fn cell_parts_keep_their_style_and_ignore_picking() {
        let mut world = World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let (shade, count) = {
            let mut commands = Commands::new(&mut queue, &world);
            let parent = commands.spawn_empty().id();
            let shade = cell_shade(
                &mut commands,
                parent,
                Node { position_type: PositionType::Absolute, width: percent(100.), height: percent(100.), ..default() },
                Color::BLACK,
                Color::WHITE,
                Some(11),
            );
            let count = cell_count(
                &mut commands,
                parent,
                "12",
                None,
                12.,
                Some(Color::WHITE),
                TextShadow { offset: Vec2::ONE, color: Color::BLACK },
            );
            (shade, count)
        };
        queue.apply(&mut world);
        assert_eq!(world.get::<ZIndex>(shade).unwrap().0, 11);
        assert_eq!(world.get::<BackgroundColor>(shade).unwrap().0, Color::BLACK);
        assert_eq!(world.get::<BorderColor>(shade).unwrap().top, Color::WHITE);
        assert!(world.get::<Pickable>(shade).is_some());
        assert_eq!(world.get::<Text>(count).unwrap().0, "12");
        let node = world.get::<Node>(count).unwrap();
        assert_eq!(node.right, px(0.));
        assert_eq!(node.bottom, px(0.));
        assert_eq!(world.get::<TextShadow>(count).unwrap().offset, Vec2::ONE);
        assert_eq!(world.get::<TextColor>(count).unwrap().0, Color::WHITE);
        assert!(world.get::<Pickable>(count).is_some());
    }
}
