use bevy::{
    prelude::*,
    render::{Extract, ExtractSchedule, RenderApp},
    window::PrimaryWindow,
};
use std::ffi::{c_int, c_uint, c_void};

use crate::benchmark::Benchmark;

// macOS SDK 的 qos_class_t 用 unsigned int 表示。
const QOS_CLASS_USER_INTERACTIVE: c_uint = 0x21;

unsafe extern "C" {
    fn pthread_self() -> *mut c_void;
    fn pthread_get_qos_class_np(thread: *mut c_void, class: *mut c_uint, relative: *mut c_int) -> c_int;
    fn pthread_set_qos_class_self_np(class: c_uint, relative: c_int) -> c_int;
}

#[derive(Default, Resource)]
struct RenderQos {
    focused: bool,
    applied_focus: bool,
    original: Option<(c_uint, c_int)>,
    compare: bool,
}

pub(crate) fn install(app: &mut App) {
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        let compare = matches!(std::env::var("BEVY_MMO_BENCHMARK_MAC_QOS_PAIR").as_deref(), Ok("1" | "sequential"));
        render.insert_resource(RenderQos { compare, ..default() }).add_systems(ExtractSchedule, extract_focus).add_systems(First, apply_focus);
    }
}

fn extract_focus(windows: Extract<Query<&Window, With<PrimaryWindow>>>, benchmark: Extract<Option<Res<Benchmark>>>, mut qos: ResMut<RenderQos>) {
    let candidate = !qos.compare || benchmark.as_deref().is_none_or(Benchmark::candidate_qos_phase);
    qos.focused = candidate && windows.single().is_ok_and(|window| window.focused);
}

// 独占系统在渲染调度的调用线程上运行。前台提交和背景渲染各用对应的 QoS。
fn apply_focus(world: &mut World) {
    let mut qos = world.resource_mut::<RenderQos>();
    if qos.focused == qos.applied_focus || std::thread::current().name() != Some("Render thread") {
        return;
    }
    qos.applied_focus = qos.focused;
    let status = if qos.focused {
        if qos.original.is_some() {
            return;
        }
        let mut class = 0;
        let mut relative = 0;
        // SAFETY: pthread_self 返回当前线程，两个输出参数都指向类型匹配的栈变量。
        let status = unsafe { pthread_get_qos_class_np(pthread_self(), &mut class, &mut relative) };
        if status != 0 || class == 0 || (class == QOS_CLASS_USER_INTERACTIVE && relative == 0) {
            if status != 0 {
                warn!("读取 macOS 渲染线程 QoS 失败，状态 {status}");
            }
            return;
        }
        // SAFETY: QoS 常量来自 macOS SDK，OS 接口只调整当前线程。
        let status = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
        if status == 0 {
            qos.original = Some((class, relative));
            debug!("macOS 前台渲染线程 QoS {class:#x} → {QOS_CLASS_USER_INTERACTIVE:#x}");
        }
        status
    } else if let Some((class, relative)) = qos.original {
        // SAFETY: 用 macOS 为当前线程返回的 QoS 及相对优先级恢复该线程。
        let status = unsafe { pthread_set_qos_class_self_np(class, relative) };
        if status == 0 {
            qos.original = None;
            debug!("macOS 渲染线程恢复 QoS {class:#x}");
        }
        status
    } else {
        return;
    };
    if status != 0 {
        warn!("应用 macOS 渲染线程 QoS 失败，状态 {status}，窗口焦点 {}", qos.focused);
    }
}
