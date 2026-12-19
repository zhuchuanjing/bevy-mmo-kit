//! 界面索引的解释器：元素树、图集切片、动画与混合表，以及按索引生成界面节点的入口。
//! 索引文件、图集目录与贴图载入方式由游戏侧给出，布局与文案留在各自的资源里。
use crate::ui::Box2d;
use bevy::{
    prelude::*,
    sprite::{BorderRect, TextureSlicer},
};
use serde::Deserialize;
use std::collections::HashMap;

/// 元素的原始属性表。
pub type Attrs = HashMap<String, String>;

#[derive(Deserialize)]
pub struct Element {
    pub kind: String,
    pub name: String,
    pub rect: Box2d,
    pub a: Attrs,
    pub children: Vec<Element>,
    pub items: Vec<Attrs>,
}

impl Element {
    pub fn get(&self, key: &str) -> &str {
        self.a.get(key).map_or("", String::as_str)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.get(key).eq_ignore_ascii_case("true")
    }

    pub fn number(&self, key: &str, default: f32) -> f32 {
        self.get(key).parse().unwrap_or(default)
    }

    pub fn pair(&self, key: &str) -> Option<Vec2> {
        let (x, y) = self.get(key).split_once(',')?;
        Some(Vec2::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
    }

    /// 按斜杠分隔的控件路径取子控件，路径上的任一段缺失时为空。
    pub fn child(&self, path: &str) -> Option<&Element> {
        path.split('/').try_fold(self, |parent, name| parent.children.iter().find(|child| child.name == name))
    }
}

#[derive(Deserialize)]
pub struct Page {
    pub key: String,
    pub path: String,
    pub group: String,
    pub title: String,
    pub windows: Vec<Element>,
}

/// 图集里的一块切片。`mode` 决定是否按 `corner` 做九宫拉伸。
#[derive(Deserialize)]
pub struct Face {
    pub atlas: String,
    pub pos: Vec2,
    pub size: Vec2,
    pub corner: Vec2,
    pub count: usize,
    pub vertical: bool,
    pub mode: String,
    pub blend: String,
}

impl Face {
    /// 第 `index` 帧的图集矩形，越界时取最后一帧。
    pub fn frame(&self, index: usize) -> Rect {
        let origin = self.pos + (index.min(self.count.saturating_sub(1)) as f32) * if self.vertical { Vec2::Y * self.size.y } else { Vec2::X * self.size.x };
        Rect::from_corners(origin, origin + self.size)
    }
}

#[derive(Deserialize)]
pub struct Blend {
    pub index: usize,
    pub color: String,
    pub op: String,
}

#[derive(Deserialize)]
pub struct Animation {
    pub atlas: String,
    pub frames: Vec<[f32; 5]>,
}

/// 一份界面索引：页面、图集切片、动画与混合表。
#[derive(Resource, Deserialize)]
pub struct Archive {
    pub pages: Vec<Page>,
    pub faces: HashMap<String, Face>,
    pub animations: HashMap<String, Animation>,
    pub blends: HashMap<String, Vec<Blend>>,
    /// 图集所在的资源目录，由游戏侧在载入后写入。
    #[serde(skip)]
    pub atlas_root: &'static str,
    /// 混合表里无法解析的颜色，由游戏侧在载入后写入。
    #[serde(skip)]
    pub light: Color,
}

impl Archive {
    pub fn atlas_path(&self, name: &str) -> String {
        format!("{}/{name}", self.atlas_root)
    }

    /// 混合表颜色：原版按 ARGB 十六进制书写，无法解析时取 `light`。
    pub fn tint(&self, raw: &str) -> Color {
        argb(raw).unwrap_or(self.light)
    }

    /// 按页面键与斜杠分隔的控件路径取控件的矩形与贴图键。
    pub fn widget(&self, sheet: &str, name: &str) -> Option<(Box2d, &str)> {
        let root = self.pages.iter().find(|page| page.key == sheet)?.windows.first()?;
        let widget = root.child(name)?;
        Some((widget.rect, widget.get("face")))
    }

    /// 按切片键生成图像节点。`load` 接收图集路径并返回贴图句柄。
    pub fn image_with(&self, key: &str, tint: Color, load: impl FnOnce(&str) -> Handle<Image>) -> Option<ImageNode> {
        let face = self.faces.get(key)?;
        let corner = face.corner.min((face.size - Vec2::ONE) * 0.5);
        let sliced = matches!(face.mode.as_str(), "DM_CORNERSRC" | "DM_ONLYBORDER" | "DM_EXTEND" | "DM_HORIEXTEND" | "DM_VERTEXTEND" | "DM_VERTSTRETCH" | "DM_HORISTRETCH");
        let image_mode = if sliced && corner.min_element() > 0. {
            NodeImageMode::Sliced(TextureSlicer { border: BorderRect::axes(corner.x, corner.y), ..default() })
        } else {
            NodeImageMode::Stretch
        };
        Some(ImageNode { image: load(&self.atlas_path(&face.atlas)), image_mode, rect: Some(face.frame(0)), color: tint, ..default() })
    }

    /// 在父节点上铺一层红边窗口框。
    pub fn window_frame_with(&self, commands: &mut Commands, parent: Entity, load: impl Fn(&str) -> Handle<Image>) {
        if let Some(sprite) = self.image_with("hongbiankuang", Color::WHITE, load) {
            commands.spawn((ChildOf(parent), Node { position_type: PositionType::Absolute, width: percent(100), height: percent(100), ..default() }, Pickable::IGNORE, sprite));
        }
    }
}

/// 界面上的一个控件，保留窗口名、控件名、类型、取值与所在窗口，供游戏系统绑定。
#[derive(Component)]
pub struct Control {
    pub sheet: String,
    pub name: String,
    pub kind: String,
    pub value: String,
    pub page: usize,
    pub path: String,
}

/// 当前路由生成的界面节点，路由变化时整体清除。
#[derive(Component)]
pub struct Overlay;

/// 原版按 ARGB 十六进制书写的颜色，解析失败时为空。
pub fn argb(raw: &str) -> Option<Color> {
    let n = u32::from_str_radix(raw.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?;
    let [a, r, g, b] = n.to_be_bytes();
    Some(Color::srgba_u8(r, g, b, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(name: &str, rect: Box2d, face: &str) -> Element {
        Element { kind: "GuiButton".into(), name: name.into(), rect, a: HashMap::from([("face".to_string(), face.to_string())]), children: Vec::new(), items: Vec::new() }
    }

    fn face(mode: &str, corner: Vec2) -> Face {
        Face { atlas: "main.png".into(), pos: Vec2::new(10., 20.), size: Vec2::new(8., 4.), corner, count: 3, vertical: false, mode: mode.into(), blend: String::new() }
    }

    #[test]
    fn face_frames_advance_horizontally_and_stop_at_the_last_frame() {
        let face = face("DM_CORNERSRC", Vec2::ZERO);
        assert_eq!(face.frame(0), Rect::from_corners(Vec2::new(10., 20.), Vec2::new(18., 24.)));
        assert_eq!(face.frame(1), Rect::from_corners(Vec2::new(18., 20.), Vec2::new(26., 24.)));
        assert_eq!(face.frame(9), face.frame(2));
    }

    #[test]
    fn widget_walks_the_child_path_and_reads_attributes() {
        let mut root = element("root", [0., 0., 10., 10.], "");
        root.children.push(element("bound", [1., 2., 3., 4.], "slot"));
        let archive = Archive {
            pages: vec![Page { key: "CharProperty".into(), path: String::new(), group: String::new(), title: String::new(), windows: vec![root] }],
            faces: HashMap::new(),
            animations: HashMap::new(),
            blends: HashMap::new(),
            atlas_root: "village/ui/xml",
        light: Color::WHITE,
        };
        assert_eq!(archive.widget("CharProperty", "bound"), Some(([1., 2., 3., 4.], "slot")));
        assert_eq!(archive.widget("CharProperty", "missing"), None);
        assert_eq!(archive.widget("missing", "bound"), None);
        assert_eq!(archive.atlas_path("main.png"), "village/ui/xml/main.png");
        let window = &archive.pages[0].windows[0];
        assert!(!window.flag("face"));
        assert_eq!(window.number("face", 3.), 3.);
        assert_eq!(window.pair("face"), None);
    }

    #[test]
    fn child_walks_the_path_and_stops_at_a_missing_name() {
        let mut root = element("root", [0., 0., 10., 10.], "");
        let mut bound = element("bound", [1., 2., 3., 4.], "slot");
        bound.children.push(element("inner", [5., 6., 7., 8.], "deep"));
        root.children.push(bound);
        assert_eq!(root.child("bound").map(|child| child.name.as_str()), Some("bound"));
        assert_eq!(root.child("bound/inner").map(|child| child.rect), Some([5., 6., 7., 8.]));
        assert!(root.child("bound/missing").is_none());
        assert!(root.child("missing").is_none());
    }

    #[test]
    fn image_uses_a_slice_border_only_for_corner_modes() {
        let mut faces = HashMap::new();
        faces.insert("sliced".to_string(), face("DM_CORNERSRC", Vec2::splat(2.)));
        faces.insert("plain".to_string(), face("DM_NORMAL", Vec2::splat(2.)));
        let archive = Archive { pages: Vec::new(), faces, animations: HashMap::new(), blends: HashMap::new(), atlas_root: "village/ui/xml", light: Color::WHITE };
        let mut loaded = String::new();
        let node = archive.image_with("sliced", Color::WHITE, |path| {
            loaded = path.to_owned();
            Handle::default()
        });
        assert_eq!(loaded, "village/ui/xml/main.png");
        let node = node.expect("缺少切片");
        assert!(matches!(node.image_mode, NodeImageMode::Sliced(_)));
        assert_eq!(node.rect, Some(Rect::from_corners(Vec2::new(10., 20.), Vec2::new(18., 24.))));
        let plain = archive.image_with("plain", Color::WHITE, |_| Handle::default()).expect("缺少切片");
        assert!(matches!(plain.image_mode, NodeImageMode::Stretch));
        assert!(archive.image_with("missing", Color::WHITE, |_| Handle::default()).is_none());
    }
}
