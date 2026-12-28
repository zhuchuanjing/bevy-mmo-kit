//! 原生端实例准备、退出同步和窗口指针输入。
use bevy::render::{
    RenderApp, RenderStartup,
    batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport},
    init_gpu_resource,
};
use bevy::{
    input::mouse::{AccumulatedMouseMotion, MouseMotion},
    prelude::*,
    window::{CursorMoved, PrimaryWindow},
};

/// 在插件组中紧接 RenderPlugin 添加。显式选择基准模式时关闭自动切换。
// RenderPlugin 完成后才能读取实际适配器，须在 MeshRenderPlugin 选择实例缓冲之前设置。
pub struct NvidiaInstances {
    pub automatic: bool,
}

impl Plugin for NvidiaInstances {
    fn build(&self, _: &mut App) {}

    fn finish(&self, app: &mut App) {
        let adapter = app
            .world()
            .resource::<bevy::render::renderer::RenderAdapterInfo>();
        if adapter.backend == wgpu_types::Backend::Vulkan && adapter.vendor == 0x10de {
            use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
            if self.automatic {
                info!("{} 使用 CPU 准备实例，Vulkan 渲染", adapter.name);
                cpu_preprocessing(app);
            }
            app.sub_app_mut(RenderApp)
                .add_systems(
                    ExtractSchedule,
                    |exit: Extract<Res<Messages<AppExit>>>, mut commands: Commands| {
                        if !exit.is_empty() {
                            commands.insert_resource(Exiting);
                        }
                    },
                )
                .add_systems(
                    Render,
                    finish_pipelines
                        .in_set(RenderSystems::PostCleanup)
                        .run_if(resource_exists::<Exiting>),
                );
        }
    }
}

#[derive(Resource)]
struct Exiting;

// 退出恰逢切档时，异步编译可能仍在 NVIDIA 驱动内。只等已经启动的任务，不再提交新管线。
fn finish_pipelines(cache: Res<bevy::render::render_resource::PipelineCache>) {
    use bevy::render::render_resource::CachedPipelineState;
    let pending = || {
        cache.pipelines().filter(|pipeline| {
            matches!(&pipeline.state, CachedPipelineState::Creating(task) if !task.is_finished())
        }).count()
    };
    let count = pending();
    if count > 0 {
        info!("退出前等待 {count} 条渲染管线完成");
        while pending() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// 在渲染插件安装后、初始化实例缓冲前选择 CPU 准备实例。
pub fn cpu_preprocessing(app: &mut App) {
    // 实例缓冲和各摄像机的渲染阶段必须使用同一种预处理模式。
    app.sub_app_mut(RenderApp)
        .insert_resource(GpuPreprocessingSupport {
            max_supported_mode: GpuPreprocessingMode::None,
        })
        .add_systems(
            RenderStartup,
            (|mut support: ResMut<GpuPreprocessingSupport>| {
                support.max_supported_mode = GpuPreprocessingMode::None
            })
                .after(init_gpu_resource::<GpuPreprocessingSupport>),
        );
}

/// 放在 InputSystems 之后、相机输入之前。原始移动消息优先，避免叠加两次。
// Wayland 可只发送窗口坐标，远程桌面注入绝对指针时就会走这条路径。
pub fn complete_mouse_motion(
    window: Single<(Entity, &Window), With<PrimaryWindow>>,
    mut raw: MessageReader<MouseMotion>,
    mut cursor: MessageReader<CursorMoved>,
    mut motion: ResMut<AccumulatedMouseMotion>,
) {
    let has_raw_motion = !raw.is_empty();
    raw.clear();
    let (primary, window) = *window;
    if has_raw_motion || !window.focused {
        cursor.clear();
        return;
    }
    let delta = cursor
        .read()
        .filter(|event| event.window == primary)
        .filter_map(|event| event.delta)
        .sum::<Vec2>();
    if delta != Vec2::ZERO {
        motion.delta = delta;
    }
}

#[cfg(any(target_os = "linux", test))]
fn unconstrained(sched: &str) -> bool {
    let value = |name: &str| {
        sched
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find_map(|(key, value)| (key.trim() == name).then(|| value.trim()))
    };
    value("uclamp.min") == Some("0")
        && value("uclamp.max") == Some("1024")
        && value("effective uclamp.min") == Some("0")
        && value("effective uclamp.max") == Some("1024")
}

#[cfg(target_os = "linux")]
/// 大型 Linux 主机的计算线程与 schedutil 提示。须在创建线程池前调用。
pub fn linux_pools(plugins: bevy::app::PluginGroupBuilder) -> bevy::app::PluginGroupBuilder {
    if !std::thread::available_parallelism().is_ok_and(|n| n.get() > 16) {
        return plugins;
    }
    let mut pools = bevy::app::TaskPoolPlugin::default();
    pools.task_pool_options.compute.max_threads = 6;
    request_frequency();
    plugins.set(pools)
}

#[cfg(target_os = "linux")]
// schedutil 在短任务之间频繁降频。只给当前主线程及随后创建的线程提示，保留已有调度约束。
fn request_frequency() {
    use std::{fs, process};
    if !fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
        .is_ok_and(|s| s.trim() == "schedutil")
    {
        return;
    }
    let Ok(sched) = fs::read_to_string("/proc/self/sched") else {
        return;
    };
    if !unconstrained(&sched) {
        return;
    }
    let pid = process::id().to_string();
    match process::Command::new("/usr/bin/uclampset")
        .args(["-m", "1024", "-p", &pid])
        .status()
    {
        Ok(status) if status.success() => {
            eprintln!("schedutil 调度提示已启用，进程 {pid}，计算线程上限 6")
        }
        Ok(status) => eprintln!("进程 {pid} 设置调度提示失败，uclampset 退出状态 {status}"),
        Err(err) => eprintln!("进程 {pid} 无法启动 /usr/bin/uclampset，{err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_existing_scheduler_constraints() {
        let sched = "uclamp.min : 0\nuclamp.max : 1024\neffective uclamp.min : 0\neffective uclamp.max : 1024";
        assert!(unconstrained(sched));
        assert!(!unconstrained(&sched.replace(
            "effective uclamp.min : 0",
            "effective uclamp.min : 64"
        )));
        assert!(!unconstrained(&sched.replace("1024", "512")));
        assert!(!unconstrained("uclamp.min : 0\nuclamp.max : 1024"));
    }

    #[test]
    fn motion_uses_only_focused_primary_deltas_without_raw_input() {
        let mut app = App::new();
        app.add_message::<CursorMoved>()
            .add_message::<MouseMotion>()
            .init_resource::<AccumulatedMouseMotion>()
            .add_systems(PreUpdate, complete_mouse_motion);
        let primary = app
            .world_mut()
            .spawn((
                PrimaryWindow,
                Window {
                    focused: true,
                    ..default()
                },
            ))
            .id();
        let other = app.world_mut().spawn_empty().id();
        let mut frame = |focused, raw: Option<Vec2>| {
            let world = app.world_mut();
            world.get_mut::<Window>(primary).unwrap().focused = focused;
            world.resource_mut::<AccumulatedMouseMotion>().delta = raw.unwrap_or_default();
            if let Some(delta) = raw {
                world.write_message(MouseMotion { delta });
            }
            for (window, delta) in [
                (primary, None),
                (other, Some(Vec2::splat(7.))),
                (primary, Some(Vec2::X)),
                (primary, Some(Vec2::Y)),
            ] {
                world.write_message(CursorMoved {
                    window,
                    position: Vec2::ZERO,
                    delta,
                });
            }
            app.update();
            app.world().resource::<AccumulatedMouseMotion>().delta
        };
        assert_eq!(frame(true, Some(Vec2::X)), Vec2::X);
        assert_eq!(frame(false, None), Vec2::ZERO);
        assert_eq!(frame(true, None), Vec2::ONE);
        assert_eq!(frame(true, Some(Vec2::ZERO)), Vec2::ZERO);
    }
}
