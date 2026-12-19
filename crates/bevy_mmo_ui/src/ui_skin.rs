//! 控件皮肤与帧动画：按悬停、按下与选中状态选帧并着色，按时间播放图集帧序列。
//! 三态颜色、行高与无法解析的混合表颜色由游戏侧给出。
use crate::ui_xml::Archive;
use bevy::{
    input::mouse::{AccumulatedMouseScroll, MouseScrollUnit},
    picking::hover::Hovered,
    prelude::*,
    ui::Pressed,
};

/// 按钮皮肤：跟随 `target` 的悬停、按下与选中状态切换 `key` 切片的帧。
#[derive(Component)]
pub struct Skin {
    pub target: Entity,
    pub key: String,
    pub tint: Color,
}

/// 图集帧动画：`period` 是每帧毫秒数，为零时按 `key` 的动画序列播放。
#[derive(Component)]
pub struct Film {
    pub key: String,
    pub period: f32,
}

/// 菜单底色：悬停与按下时的颜色。
#[derive(Component)]
pub struct MenuColor {
    pub normal: Color,
    pub hover: Color,
    pub pressed: Color,
}

/// 单选项：选中状态参与皮肤选帧。
#[derive(Component)]
pub struct Choice {
    pub group: Option<Entity>,
    pub index: usize,
    pub checked: bool,
}

/// 可滚动区域，括号里是行滚动时的行高。
#[derive(Component)]
pub struct Reading(pub f32);

/// `key` 切片在当前状态下的图集矩形与着色。切片缺失时为空。
pub fn skin_frame(archive: &Archive, key: &str, tint: Color, hover: bool, down: bool, selected: bool) -> Option<(Rect, Color)> {
    let face = archive.faces.get(key)?;
    let mut tint = tint;
    let mut index = if selected { 2 } else { 0 };
    if let Some(states) = archive.blends.get(&face.blend) {
        // 四态表只有悬停与按下，六态表再分选中，其余按「选中 × 悬停」与「按下 × 选中」展开。
        let i = match states.len() {
            4 => {
                if down {
                    2
                } else {
                    usize::from(hover)
                }
            }
            6 => {
                if down {
                    4
                } else if selected {
                    2
                } else {
                    usize::from(hover)
                }
            }
            _ => {
                if down {
                    4 + usize::from(selected)
                } else {
                    2 * usize::from(selected) + usize::from(hover)
                }
            }
        };
        if let Some(state) = states.get(i) {
            index = state.index;
            tint = if state.op.ends_with("ADDSMOOTH") {
                Color::linear_rgb(1.6, 1.6, 1.45)
            } else if state.op.ends_with("SUBTRACT") {
                Color::linear_rgb(0.54, 0.54, 0.54)
            } else {
                archive.tint(&state.color)
            };
        }
    } else if face.count >= 8 {
        index = if down { 4 + usize::from(selected) } else { index + usize::from(hover) };
    } else if down || hover || selected {
        index = if down { 2 } else { 1 };
        if face.count == 1 {
            tint = Color::linear_rgb(1.5, 1.4, 1.1);
        }
    }
    Some((face.frame(index), tint))
}

/// `key` 在 `ms` 毫秒处的图集矩形。`period` 大于零时按切片帧循环，否则按动画序列取帧；
/// 序列为空时没有可显示的帧。
pub fn film_frame(archive: &Archive, key: &str, period: f32, ms: f32) -> Option<(Rect, Color)> {
    if period > 0. {
        let face = &archive.faces[key];
        Some((face.frame((ms / period) as usize % face.count.max(1)), Color::WHITE))
    } else {
        let seq = &archive.animations[key].frames;
        let total = seq.iter().map(|v| v[4]).sum::<f32>();
        let mut t = ms % total.max(1.);
        let [x, y, w, h, _] = seq
            .iter()
            .find(|f| {
                t -= f[4];
                t < 0.
            })
            .copied()?;
        Some((Rect::new(x, y, x + w, y + h), Color::WHITE))
    }
}

/// 菜单底色与按钮皮肤逐帧跟随悬停、按下和选中状态。
pub fn animate(
    time: Res<Time>,
    archive: Res<Archive>,
    mut images: Query<(&mut ImageNode, Option<&Skin>, Option<&Film>), Or<(With<Skin>, With<Film>)>>,
    buttons: Query<(&Hovered, Has<Pressed>, Option<&Choice>)>,
    mut menus: Query<(&Hovered, Has<Pressed>, &MenuColor, &mut BackgroundColor)>,
) {
    let ms = time.elapsed_secs() * 1000.;
    for (hover, down, colors, mut color) in &mut menus {
        let next = if down {
            colors.pressed
        } else if hover.0 {
            colors.hover
        } else {
            colors.normal
        };
        if color.0 != next {
            color.0 = next;
        }
    }
    for (mut image, skin, film) in &mut images {
        let (rect, tint) = if let Some(skin) = skin {
            let Ok((hover, down, option)) = buttons.get(skin.target) else {
                continue;
            };
            let Some(frame) = skin_frame(&archive, &skin.key, skin.tint, hover.0, down, option.is_some_and(|choice| choice.checked)) else {
                continue;
            };
            frame
        } else if let Some(film) = film {
            let Some(frame) = film_frame(&archive, &film.key, film.period, ms) else {
                continue;
            };
            frame
        } else {
            continue;
        };
        if image.rect != Some(rect) {
            image.rect = Some(rect);
        }
        if image.color != tint {
            image.color = tint;
        }
    }
}

/// 行滚动按行高换算，像素滚动按缩放还原成逻辑像素。
pub fn logical_scroll(delta: &AccumulatedMouseScroll, inverse_scale: f32, line_height: f32) -> f32 {
    // winit 已将浏览器的像素滚动量换成物理像素。只有行滚动需要乘行高。
    delta.delta.y * match delta.unit {
        MouseScrollUnit::Line => line_height,
        MouseScrollUnit::Pixel => inverse_scale,
    }
}

/// 鼠标悬停的可滚动区域按滚轮移动，停在内容范围内。
pub fn scroll(delta: Res<AccumulatedMouseScroll>, mut readers: Query<(&ComputedNode, &Hovered, &mut ScrollPosition, &Reading)>) {
    if delta.delta.y == 0. {
        return;
    }
    for (node, hover, mut pos, reading) in &mut readers {
        if hover.0 {
            let end = (node.content_size().y - node.size().y).max(0.) * node.inverse_scale_factor();
            // 自动贴底时 ScrollPosition 可大于内容高度，布局系统只钳制绘制位置。
            let current = pos.0.y.clamp(0., end);
            pos.0.y = (current - logical_scroll(&delta, node.inverse_scale_factor(), reading.0)).clamp(0., end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_xml::{Animation, Blend, Face};
    use std::collections::HashMap;

    fn face(count: usize, blend: &str) -> Face {
        Face { atlas: "main.png".into(), pos: Vec2::ZERO, size: Vec2::new(8., 8.), corner: Vec2::ZERO, count, vertical: false, mode: "DM_NORMAL".into(), blend: blend.into() }
    }

    fn archive(faces: HashMap<String, Face>, blends: HashMap<String, Vec<Blend>>, animations: HashMap<String, Animation>) -> Archive {
        Archive { pages: Vec::new(), faces, animations, blends, atlas_root: "village/ui/xml", light: Color::srgb(1., 0.97, 0.87) }
    }

    #[test]
    fn six_state_blend_picks_frame_and_tint() {
        let mut faces = HashMap::new();
        faces.insert("btn".to_string(), face(16, "btnBlend"));
        let states = (0..6)
            .map(|i| Blend { index: 10 + i, color: "0xFF804020".into(), op: if i == 4 { "OP_ADDSMOOTH".into() } else if i == 2 { "OP_SUBTRACT".into() } else { "OP_NONE".into() } })
            .collect();
        let archive = archive(faces, HashMap::from([("btnBlend".to_string(), states)]), HashMap::new());
        let btn = &archive.faces["btn"];
        // 常态取 0，悬停取 1，选中取 2，按下取 4。
        assert_eq!(skin_frame(&archive, "btn", Color::WHITE, false, false, false), Some((btn.frame(10), Color::srgba_u8(0x80, 0x40, 0x20, 0xff))));
        assert_eq!(skin_frame(&archive, "btn", Color::WHITE, true, false, false).unwrap().0, btn.frame(11));
        assert_eq!(skin_frame(&archive, "btn", Color::WHITE, false, false, true).unwrap(), (btn.frame(12), Color::linear_rgb(0.54, 0.54, 0.54)));
        assert_eq!(skin_frame(&archive, "btn", Color::WHITE, false, true, false).unwrap(), (btn.frame(14), Color::linear_rgb(1.6, 1.6, 1.45)));
        // 切片缺失时为空。
        assert_eq!(skin_frame(&archive, "missing", Color::WHITE, false, false, false), None);
    }

    #[test]
    fn slices_without_blend_follow_frame_count() {
        let mut faces = HashMap::new();
        faces.insert("wide".to_string(), face(8, ""));
        faces.insert("narrow".to_string(), face(3, ""));
        faces.insert("single".to_string(), face(1, ""));
        let archive = archive(faces, HashMap::new(), HashMap::new());
        // 八帧以上：常态 0、悬停 1、选中 2、按下 4、按下且选中 5。
        assert_eq!(skin_frame(&archive, "wide", Color::WHITE, false, false, false).unwrap().0, archive.faces["wide"].frame(0));
        assert_eq!(skin_frame(&archive, "wide", Color::WHITE, true, false, false).unwrap().0, archive.faces["wide"].frame(1));
        assert_eq!(skin_frame(&archive, "wide", Color::WHITE, false, false, true).unwrap().0, archive.faces["wide"].frame(2));
        assert_eq!(skin_frame(&archive, "wide", Color::WHITE, false, true, true).unwrap().0, archive.faces["wide"].frame(5));
        // 不足八帧：按下取 2，其余激活态取 1。
        assert_eq!(skin_frame(&archive, "narrow", Color::WHITE, true, false, false).unwrap().0, archive.faces["narrow"].frame(1));
        assert_eq!(skin_frame(&archive, "narrow", Color::WHITE, false, true, false).unwrap().0, archive.faces["narrow"].frame(2));
        // 单帧切片激活时整体提亮。
        assert_eq!(skin_frame(&archive, "single", Color::WHITE, true, false, false).unwrap().1, Color::linear_rgb(1.5, 1.4, 1.1));
        assert_eq!(skin_frame(&archive, "single", Color::WHITE, false, false, false).unwrap().1, Color::WHITE);
    }

    #[test]
    fn film_loops_slices_and_follows_sequences() {
        let mut faces = HashMap::new();
        faces.insert("spin".to_string(), face(4, ""));
        let mut animations = HashMap::new();
        animations.insert("seq".to_string(), Animation { atlas: "main.png".into(), frames: vec![[0., 0., 8., 8., 100.], [8., 0., 8., 8., 200.]] });
        let archive = archive(faces, HashMap::new(), animations);
        // 每帧 100 毫秒，四帧循环。
        assert_eq!(film_frame(&archive, "spin", 100., 250.).unwrap().0, archive.faces["spin"].frame(2));
        assert_eq!(film_frame(&archive, "spin", 100., 450.).unwrap().0, archive.faces["spin"].frame(0));
        // 序列按各帧时长取帧，三百毫秒循环。
        assert_eq!(film_frame(&archive, "seq", 0., 50.).unwrap().0, Rect::new(0., 0., 8., 8.));
        assert_eq!(film_frame(&archive, "seq", 0., 150.).unwrap().0, Rect::new(8., 0., 16., 8.));
        assert_eq!(film_frame(&archive, "seq", 0., 350.).unwrap().0, Rect::new(0., 0., 8., 8.));
    }

    #[test]
    fn distinguish_pixel_and_line_scroll() {
        let mut scroll = AccumulatedMouseScroll { unit: MouseScrollUnit::Pixel, delta: Vec2::new(0., -120.), ..default() };
        assert_eq!(logical_scroll(&scroll, 1., 26.), -120.);
        assert_eq!(logical_scroll(&scroll, 0.5, 26.), -60.);
        assert_eq!(logical_scroll(&scroll, 0.5, 20.), -60.);
        scroll.unit = MouseScrollUnit::Line;
        scroll.delta.y = 3.;
        assert_eq!(logical_scroll(&scroll, 0.5, 26.), 78.);
        assert_eq!(logical_scroll(&scroll, 0.5, 20.), 60.);
    }
}
