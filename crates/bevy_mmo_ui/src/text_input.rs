// Web 端只转交焦点内的输入事件。字段约束、光标和编辑历史仍由 Bevy 维护。
use bevy::{
    input_focus::InputFocus,
    prelude::*,
    text::{EditableText, PreeditCursor, TextEdit, TextReadWriteMode},
    ui::InteractionDisabled,
    ui_widgets::{ImeSystems, TextInput},
    window::PrimaryWindow,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_namespace = bevy_mmo)]
extern "C" {
    fn text_edits(field: u32, x: f32, y: f32, generation: u32, ime: bool) -> Option<js_sys::Array>;
}

pub fn install(app: &mut App) {
    app.add_systems(PreUpdate, transfer.after(ImeSystems::ToggleWindowIMEInput).before(ImeSystems::HandleEvents));
}

fn transfer(
    window: Single<&Window, With<PrimaryWindow>>,
    focus: Res<InputFocus>,
    mut fields: Query<(&mut EditableText, &TextReadWriteMode), (With<TextInput>, Without<InteractionDisabled>)>,
    mut attached: Local<bool>,
) {
    let Some((id, mut edit)) = focus.get().and_then(|id| {
        let (edit, mode) = fields.get_mut(id).ok()?;
        (*mode == TextReadWriteMode::Editable).then_some((id, edit))
    }) else {
        if *attached {
            text_edits(0, 0., 0., 0, false);
            *attached = false;
        }
        return;
    };
    *attached = true;
    let pos = window.ime_position;
    let Some(changes) = text_edits(id.index_u32() + 1, pos.x, pos.y, id.generation().to_bits(), window.ime_enabled) else { return };
    for index in (0..changes.length()).step_by(2) {
        let Some(value) = changes.get(index + 1).as_string() else { continue };
        let kind = changes.get(index);
        let action = match kind.as_bool() {
            Some(true) => TextEdit::ImeSetCompose { cursor: Some(PreeditCursor { anchor: value.len(), focus: value.len() }), value: value.into() },
            Some(false) => TextEdit::ImeCommit { value: value.into() },
            None if kind.as_string().as_deref() == Some("all") => TextEdit::SelectAll,
            None if kind.as_string().as_deref() == Some("paste") => TextEdit::Insert(value.into()),
            // 触摸设备上的删除键作用在隐藏输入框里，那边没有内容可删，由游戏按自己的光标执行。
            None if kind.as_string().as_deref() == Some("backspace") => TextEdit::Backspace,
            None if kind.as_string().as_deref() == Some("delete") => TextEdit::Delete,
            None if kind.as_string().as_deref() == Some("backspace-word") => TextEdit::BackspaceWord,
            None if kind.as_string().as_deref() == Some("delete-word") => TextEdit::DeleteWord,
            None => continue,
        };
        edit.queue_edit(action);
    }
}
