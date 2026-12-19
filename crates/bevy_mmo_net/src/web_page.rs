//! 网页入口桥：窗口与资源插件、页面脚本接口、平台账号会话、鼠标取消与就绪信号。
//!
//! 入口页由各游戏提供，这里只声明共用的 `jhsg` 命名空间接口。
//! 游戏专属的页面钩子由游戏侧自行声明。
use bevy_mmo_ui::text_input;
use bevy::{
    asset::AssetMetaCheck,
    log::warn,
    picking::{
        PickingSystems,
        events::PointerState,
        pointer::{PointerAction, PointerButton, PointerId, PointerInput, PointerLocation, PointerPressState},
    },
    prelude::*,
    ui::Pressed,
};
use std::{cell::RefCell, io};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_namespace = jhsg)]
extern "C" {
    /// 游戏服端口，由入口页给出。
    pub fn game_port() -> u16;
    /// 关闭全部连接并离开游戏。
    pub fn quit();
    /// 本次运行是否需要平台账号登录。
    pub fn platform_required() -> bool;
    /// 页面显示失败原因并收集诊断信息。
    pub fn failure(reason: &str);
    fn file(path: &str) -> Option<js_sys::Uint8Array>;
    fn ready();
    /// 页面按地图号预载场景资源，编号含义由各游戏入口页定义。
    #[wasm_bindgen(catch)]
    async fn load_scene(map: i32) -> Result<JsValue, JsValue>;
    /// 目标地图的资源是否已经就绪。
    pub fn map_ready(map: i32) -> bool;
    /// 页面是否正在切换场景。
    pub fn switching() -> bool;
    /// 通知页面地图已经显示，可以撤掉载入遮罩。
    pub fn scene_visible(map: i32);
    fn take_mouse_cancellation() -> bool;
    // 平台账号登录。网页向账号服务换取会话令牌，回包是 JSON 文本。
    #[wasm_bindgen(catch)]
    async fn platform_login(email: String, password: String) -> Result<String, JsValue>;
    // 浏览器已登录时的身份确认。网页只向账号服务确认账号，令牌在握手 Cookie 里。
    #[wasm_bindgen(catch)]
    async fn platform_session() -> Result<String, JsValue>;
    #[wasm_bindgen(js_name = "open_platform_site")]
    fn open_site();
}

thread_local! {
    // 平台会话：账号名与游戏服校验用的令牌。
    static SESSION: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

/// 当前平台会话。没有登录时返回空。
pub fn session() -> Option<(String, String)> {
    SESSION.with(|slot| slot.borrow().clone())
}

/// 记录平台会话。
pub fn set_session(session: Option<(String, String)>) {
    SESSION.with(|slot| *slot.borrow_mut() = session);
}

/// 用平台账号登录，返回账号名与令牌。
pub async fn sign_in_platform(email: String, password: String) -> io::Result<(String, String)> {
    let raw = platform_login(email, password).await.map_err(|error| {
        io::Error::other(error.as_string().unwrap_or_else(|| "平台账号登录失败".into()))
    })?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|error| io::Error::other(format!("平台账号登录回包无效 {error}")))?;
    let account = value.get("account").and_then(|item| item.as_str()).unwrap_or_default().to_owned();
    let token = value.get("token").and_then(|item| item.as_str()).unwrap_or_default().to_owned();
    if account.is_empty() || token.is_empty() {
        return Err(io::Error::other("平台账号登录未返回账号或令牌"));
    }
    Ok((account, token))
}

/// 浏览器已登录时返回账号名；令牌留空，由游戏服用握手 Cookie 校验。未登录返回空。
pub async fn current_platform_session() -> io::Result<Option<String>> {
    let raw = platform_session().await.map_err(|error| {
        io::Error::other(error.as_string().unwrap_or_else(|| "读取浏览器登录状态失败".into()))
    })?;
    if raw.is_empty() {
        return Ok(None);
    }
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|error| io::Error::other(format!("浏览器登录状态回包无效 {error}")))?;
    let account = value.get("account").and_then(|item| item.as_str()).unwrap_or_default();
    if account.is_empty() {
        return Ok(None);
    }
    Ok(Some(account.to_owned()))
}

/// 打开账号服务的注册页面。
pub fn open_platform_site() {
    open_site();
}

/// 地图编号只取自游戏服入场确认，下载失败时保留原画面。
pub async fn prepare_scene(map: i32) -> io::Result<()> {
    load_scene(map).await.map(|_| ()).map_err(|err| io::Error::other(err.as_string().unwrap_or_else(|| format!("{err:?}"))))
}

fn resource(prefix: &str, file_name: &str) -> io::Result<js_sys::Uint8Array> {
    let key = format!("{prefix}/{file_name}");
    file(&key).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("未加载网页资源 {key}")))
}

/// 读取页面已载入的一份资源。
pub fn pack_bytes(prefix: &str, file: &str) -> io::Result<Vec<u8>> {
    Ok(resource(prefix, file)?.to_vec())
}

/// 已载入资源的原始字节数。
pub fn pack_size(prefix: &str, file: &str) -> io::Result<u64> {
    Ok(resource(prefix, file)?.length().into())
}

/// 网页构建的默认插件：资源不做元文件检查，画布挂在 `#game` 上并随父容器缩放。
pub fn plugins(title: String) -> bevy::app::PluginGroupBuilder {
    DefaultPlugins.set(AssetPlugin { meta_check: AssetMetaCheck::Never, ..default() }).set(WindowPlugin {
        primary_window: Some(Window {
            title,
            canvas: Some("#game".into()),
            fit_canvas_to_parent: true,
            prevent_default_event_handling: true,
            ..default()
        }),
        ..default()
    })
}

/// 安装页面桥共用的系统：动态模糊着色器补丁、鼠标取消、输入法桥与就绪信号。
pub fn install(app: &mut App) {
    motion_blur(app);
    pbr_handle_aliases(app);
    app.add_systems(First, cancel_mouse.before(PickingSystems::Input).run_if(take_mouse_cancellation));
    text_input::install(app);
    app.add_systems(Last, |mut frames: Local<u32>| {
        *frames += 1;
        if *frames == 6 {
            ready();
        }
    });
}

fn cancel_mouse(
    mut commands: Commands,
    mut buttons: ResMut<ButtonInput<MouseButton>>,
    pointers: Res<PointerState>,
    mut mouse_pointer: Query<(&PointerId, &PointerLocation, &mut PointerPressState)>,
    parents: Query<&ChildOf>,
    pressed: Query<(), With<Pressed>>,
    mut input: MessageWriter<PointerInput>,
) {
    buttons.reset_all();
    // Cancel 只发给当前悬停对象。也清掉鼠标最初按下的按钮，避免它继续拦截场景输入。
    if let Some(primary) = pointers.get(PointerId::Mouse, PointerButton::Primary) {
        for &target in primary.pressing.keys() {
            for entity in std::iter::once(target).chain(parents.iter_ancestors(target)) {
                if pressed.contains(entity) {
                    commands.entity(entity).remove::<Pressed>();
                }
            }
        }
    }
    if let Some((_, location, mut press)) = mouse_pointer.iter_mut().find(|(id, _, _)| **id == PointerId::Mouse) {
        press.set_if_neq(default());
        if let Some(location) = location.location() {
            input.write(PointerInput::new(PointerId::Mouse, location.clone(), PointerAction::Cancel));
        }
    }
}

// WebGPU 要求分歧分支中的采样显式指定层级。两个屏幕缓冲都只有第 0 层。
fn motion_blur(app: &App) {
    use bevy::asset::io::embedded::EmbeddedAssetRegistry;
    use std::path::Path;
    let registry = app.world().resource::<EmbeddedAssetRegistry>();
    let key = Path::new("bevy_post_process/motion_blur/motion_blur.wesl");
    let source = registry.remove_asset(key).expect("Bevy 动态模糊源码路径已变动");
    let mut shader = std::str::from_utf8(source.value()).unwrap().to_owned();
    for texture in ["screen_texture", "motion_vectors"] {
        let sample = format!("textureSample({texture}, texture_sampler, sample_uv)");
        shader = shader.replace(&sample, &format!("textureSampleLevel({texture}, texture_sampler, sample_uv, 0.0)"));
    }
    registry.insert_asset(key.into(), key, shader.into_bytes());
}

// 旧版 Chrome（实测 132）的 WGSL 校验不允许句柄类型（贴图、采样器）作为 `let` 的类型，
// Bevy 的 PBR 着色器却把绑定赋给局部 `let` 再采样。这里把别名整组删掉，在使用处直接写
// 非 bindless 分支的绑定表达式。网页上取不到绑定数组，BINDLESS 分支不会启用（线上核验：
// 45 个着色器模块里没有一个带 bindless 分支），折叠到另一支是安全的。
//
// 从这里到「句柄别名补丁结束」为止的代码不依赖 Bevy，可以单独取出来对源码核对。

/// 一处已折叠的句柄别名。
struct Alias {
    /// 声明所在块的层深，块关闭时失效。
    depth: usize,
    name: String,
    expr: String,
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn ident_end(bytes: &[u8], start: usize) -> usize {
    let mut index = start;
    while index < bytes.len() && is_ident_continue(bytes[index]) {
        index += 1;
    }
    index
}

/// 跳过空白与注释，返回下一个有效位置。
fn skip_trivia(source: &str, mut index: usize) -> usize {
    let bytes = source.as_bytes();
    while index < bytes.len() {
        match bytes[index] {
            b' ' | b'\t' | b'\r' | b'\n' => index += 1,
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = source[index..].find('\n').map_or(bytes.len(), |offset| index + offset + 1);
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = source[index + 2..].find("*/").map_or(bytes.len(), |offset| index + 2 + offset + 2);
            }
            _ => break,
        }
    }
    index
}

/// 读一条语句：带花括号的块，或到分号为止。返回语句结束位置与原文。
/// 遇到嵌套的块或下一条指令说明这不是一条简单语句，按读不出处理。
fn statement(source: &str, start: usize) -> Option<(usize, &str)> {
    let bytes = source.as_bytes();
    let start = skip_trivia(source, start);
    let mut index = start;
    let mut block = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                index = source[index..].find('\n').map_or(bytes.len(), |offset| index + offset + 1);
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = source[index + 2..].find("*/").map_or(bytes.len(), |offset| index + 2 + offset + 2);
            }
            b'{' => {
                block += 1;
                index += 1;
            }
            b'}' => {
                if block == 0 {
                    return None;
                }
                block -= 1;
                index += 1;
                if block == 0 {
                    return Some((index, &source[start..index]));
                }
            }
            b';' if block == 0 => return Some((index + 1, &source[start..index + 1])),
            b'@' if block == 0 => return None,
            _ => index += 1,
        }
    }
    None
}

/// 解析 `let 名字 = 表达式;`，返回名字与表达式。
fn let_binding(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix("let")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let equals = rest.find('=')?;
    let name = rest[..equals].trim();
    if name.is_empty() || !name.bytes().all(is_ident_continue) || !is_ident_start(name.as_bytes()[0]) {
        return None;
    }
    let expr = rest[equals + 1..].trim().trim_end_matches(';').trim().to_owned();
    Some((name.to_owned(), expr))
}

/// 表达式是贴图或采样器绑定：一条绑定路径，且以 `_texture` 或 `_sampler` 结尾。
fn is_handle_binding(expr: &str) -> bool {
    !expr.is_empty()
        && expr.bytes().all(|byte| is_ident_continue(byte) || byte == b':')
        && (expr.ends_with("_texture") || expr.ends_with("_sampler"))
}

/// 识别 `@if(BINDLESS) let 名字 = …; @else let 名字 = …;` 这种句柄别名组。
/// 返回整组的结束位置、别名与非 bindless 分支的绑定表达式。
fn alias_group(source: &str, start: usize) -> Option<(usize, String, String)> {
    let bytes = source.as_bytes();
    if !source[start..].starts_with("@if") {
        return None;
    }
    let open = skip_trivia(source, start + 3);
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let close = source[open..].find(')')? + open;
    if source[open + 1..close].trim() != "BINDLESS" {
        return None;
    }
    let (then_end, then_text) = statement(source, close + 1)?;
    let else_start = skip_trivia(source, then_end);
    if !source[else_start..].starts_with("@else") {
        return None;
    }
    let (else_end, else_text) = statement(source, else_start + 5)?;
    let (then_name, _) = let_binding(then_text)?;
    let (else_name, else_expr) = let_binding(else_text)?;
    if then_name != else_name || !is_handle_binding(&else_expr) {
        return None;
    }
    Some((else_end, else_name, else_expr))
}

/// 把源码里的句柄别名折叠成使用处的绑定表达式，返回新源码与折叠的组数。
fn inline_handle_aliases(source: &str) -> (String, usize) {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut aliases: Vec<Alias> = Vec::new();
    let mut depth = 0usize;
    let mut folded = 0usize;
    // 上一个有效字符。只有紧跟在 `{` 或 `;` 之后的别名组才是完整语句，
    // 折叠后不会给无花括号的 `@if` 留下没有语句的悬空分支。
    let mut previous = b'\0';
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            let end = source[index..].find('\n').map_or(bytes.len(), |offset| index + offset);
            out.push_str(&source[index..end]);
            index = end;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let end = source[index + 2..].find("*/").map_or(bytes.len(), |offset| index + 2 + offset + 2);
            out.push_str(&source[index..end]);
            index = end;
            continue;
        }
        if byte == b'@' && (previous == b'{' || previous == b';') {
            if let Some((end, name, expr)) = alias_group(source, index) {
                aliases.push(Alias { depth, name, expr });
                folded += 1;
                index = end;
                continue;
            }
        }
        if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            aliases.retain(|alias| alias.depth < depth);
            depth = depth.saturating_sub(1);
        }
        if is_ident_start(byte) {
            let end = ident_end(bytes, index);
            let word = &source[index..end];
            // 成员访问与路径段不替换，避免把 `a.texture`、`a::texture` 改坏。
            let member = previous == b'.' || previous == b':';
            match aliases.iter().rev().find(|alias| alias.name == word) {
                Some(alias) if !member => out.push_str(&alias.expr),
                _ => out.push_str(word),
            }
            previous = bytes[end - 1];
            index = end;
            continue;
        }
        let width = source[index..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&source[index..index + width]);
        if !byte.is_ascii_whitespace() {
            previous = byte;
        }
        index += width;
    }
    (out, folded)
}

/// 扫出仍是句柄别名的 `let` 声明；补丁之后应当为空。
fn handle_aliases(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'/' && (bytes.get(index + 1) == Some(&b'/') || bytes.get(index + 1) == Some(&b'*')) {
            index = skip_trivia(source, index);
            continue;
        }
        if !is_ident_start(byte) {
            index += source[index..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let end = ident_end(bytes, index);
        if &source[index..end] == "let" {
            // 语句从 `let` 本身读起，否则原文里没有 `let` 前缀，解析不出来。
            if let Some((statement_end, text)) = statement(source, index) {
                if let Some((name, expr)) = let_binding(text) {
                    if is_handle_binding(&expr) {
                        found.push(format!("{name} = {expr}"));
                    }
                }
                index = statement_end;
                continue;
            }
        }
        index = end;
    }
    found
}

// 句柄别名补丁结束。

/// 给 Bevy 的 PBR 着色器打句柄别名补丁：三个文件都带贴图或采样器的局部别名。
/// 登记路径变动或补丁不完整时记一条警告，诊断面板的「控制台记录」里能看到。
fn pbr_handle_aliases(app: &App) {
    use bevy::asset::io::embedded::EmbeddedAssetRegistry;
    use std::path::Path;
    let registry = app.world().resource::<EmbeddedAssetRegistry>();
    for key in [
        "bevy_pbr/render/pbr_fragment.wesl",
        "bevy_pbr/render/pbr_prepass.wesl",
        "bevy_pbr/render/pbr_prepass_functions.wesl",
    ] {
        let path = Path::new(key);
        let Some(source) = registry.remove_asset(path) else {
            warn!("Bevy 着色器 {key} 不在内嵌资源里，句柄别名补丁没有应用");
            continue;
        };
        let text = std::str::from_utf8(source.value()).unwrap().to_owned();
        let (patched, folded) = inline_handle_aliases(&text);
        let left = handle_aliases(&patched);
        if folded == 0 || !left.is_empty() {
            warn!("Bevy 着色器 {key} 的句柄别名补丁不完整：折叠 {folded} 组，仍有 {} 处 {left:?}", left.len());
        }
        registry.insert_asset(path.into(), path, patched.into_bytes());
    }
}
