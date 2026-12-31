//! 性能基准：解析测量参数、统计帧时并输出。场景的固定机位与其它测量前的准备由游戏侧给出。
use bevy::{diagnostic::FrameCount, prelude::*, shader::Shader, window::{PrimaryWindow, WindowOccluded}};
use std::{io::Write, path::PathBuf, time::SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Cpu,
}

impl Mode {
    pub fn platform_default() -> Self {
        // Apple Silicon 的 Metal 路径在场景中使用 CPU 准备实例耗时更低。
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) { Self::Cpu } else { Self::Auto }
    }
}

#[derive(Resource)]
pub struct Benchmark {
    scene: String,
    mode: Mode,
    size: (u32, u32),
    fixed_quality: bool,
    times: Vec<f64>,
    ready: u32,
    elapsed_ms: f64,
    duration_ms: f64,
    warmup_seconds: f64,
    phase_start: f64,
    shader_pair: Option<ShaderPair>,
    frame_log: Option<PathBuf>,
    frame_rows: Vec<(u32, f64, usize, bool, bool)>,
    log_anchor: Option<(u128, f64)>,
    occluded: bool,
}

struct ShaderPair {
    asset: String,
    stock: String,
    candidate: String,
    phase: usize,
    sequential: bool,
}

impl ShaderPair {
    // 首轮先用进程启动时选中的候选。交换顺序时让两组都经历同一段负载漂移。
    const CANDIDATE: [bool; 8] = [true, false, false, true, false, true, true, false];

    fn from_env() -> Option<Self> {
        let asset = std::env::var("BEVY_MMO_BENCHMARK_SHADER_ASSET").ok()?;
        let read = |key| {
            let path = std::env::var(key).unwrap_or_else(|err| panic!("缺少着色器对照设置 {key}：{err}"));
            std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("不能读取对照着色器 {path}：{err}"))
        };
        Some(Self {
            asset, stock: read("BEVY_MMO_BENCHMARK_SHADER_STOCK"), candidate: read("BEVY_MMO_BENCHMARK_SHADER_CANDIDATE"), phase: 0,
            sequential: std::env::var("BEVY_MMO_BENCHMARK_MAC_QOS_PAIR").as_deref() == Ok("sequential"),
        })
    }

    fn tests_qos(&self) -> bool {
        self.sequential && self.phase < Self::CANDIDATE.len()
    }

    fn enabled(&self) -> bool {
        Self::CANDIDATE[self.phase % Self::CANDIDATE.len()]
    }

    fn enhanced_shader(&self) -> bool {
        self.tests_qos() || self.enabled()
    }

    fn label(&self) -> &'static str {
        if self.enabled() { "candidate" } else { "stock" }
    }

    fn advance(&mut self, commands: &mut Commands) -> bool {
        let old = self.enhanced_shader();
        self.phase += 1;
        if self.phase >= Self::CANDIDATE.len() * if self.sequential { 2 } else { 1 } {
            return false;
        }
        let new = self.enhanced_shader();
        if old != new && self.stock != self.candidate {
            let path = self.asset.clone();
            let source = if new { self.candidate.clone() } else { self.stock.clone() };
            commands.queue(move |world: &mut World| {
                let handle = world.resource::<AssetServer>().load::<Shader>(path.clone());
                world.resource_mut::<Assets<Shader>>().insert(handle.id(), Shader::from_wesl(source, path)).expect("对照着色器句柄失效");
            });
        }
        true
    }
}

impl Benchmark {
    #[cfg(target_os = "macos")]
    pub(crate) fn candidate_qos_phase(&self) -> bool {
        self.shader_pair.as_ref().is_some_and(|pair| pair.phase < ShaderPair::CANDIDATE.len() && pair.enabled())
    }

    /// 解析 `--benchmark [场景]`、`--benchmark-size 宽x高` 和 `--benchmark-mode cpu|auto`。未指定时返回 `None`。
    pub fn from_args() -> Option<Self> {
        let args = std::env::args().collect::<Vec<_>>();
        let scene = match args.iter().position(|arg| arg == "--benchmark") {
            None => return None,
            Some(i) => args.get(i + 1).filter(|arg| !arg.starts_with("--")).cloned().unwrap_or_else(|| "spawn".to_owned()),
        };
        let size = args.windows(2).find(|pair| pair[0] == "--benchmark-size").map_or((2560, 1440), |pair| {
            let (w, h) = pair[1].split_once('x').expect("窗口分辨率格式应为宽x高");
            let (w, h) = (w.parse().expect("窗口宽度无效"), h.parse().expect("窗口高度无效"));
            assert!((640..=3840).contains(&w) && (360..=2160).contains(&h), "测量窗口尺寸超出范围");
            (w, h)
        });
        let mode = match args.windows(2).find(|pair| pair[0] == "--benchmark-mode").map(|pair| pair[1].as_str()) {
            Some("cpu") => Mode::Cpu,
            Some("auto") => Mode::Auto,
            None => Mode::platform_default(),
            _ => panic!("无效测量模式"),
        };
        let seconds = std::env::var("BEVY_MMO_BENCHMARK_SECONDS").map_or(5, |value| {
            value.parse::<u32>().expect("BEVY_MMO_BENCHMARK_SECONDS 应为整数秒")
        });
        assert!((1..=180).contains(&seconds), "BEVY_MMO_BENCHMARK_SECONDS 超出 1 至 180 秒");
        let warmup = std::env::var("BEVY_MMO_BENCHMARK_WARMUP_SECONDS").map_or(4, |value| {
            value.parse::<u32>().expect("BEVY_MMO_BENCHMARK_WARMUP_SECONDS 应为整数秒")
        });
        assert!((4..=60).contains(&warmup), "BEVY_MMO_BENCHMARK_WARMUP_SECONDS 超出 4 至 60 秒");
        Some(Self {
            scene, mode, size, fixed_quality: std::env::var("BEVY_MMO_BENCHMARK_FIXED_QUALITY").as_deref() == Ok("1"),
            times: Vec::with_capacity(2400), ready: 0, elapsed_ms: 0.,
            duration_ms: f64::from(seconds) * 1_000.,
            warmup_seconds: f64::from(warmup),
            phase_start: 0., shader_pair: ShaderPair::from_env(),
            frame_log: std::env::var_os("BEVY_MMO_BENCHMARK_FRAME_LOG").map(PathBuf::from),
            frame_rows: Vec::new(), log_anchor: None, occluded: false,
        })
    }

    /// 测量场景名，输出行里的第一项。
    pub fn scene(&self) -> &str {
        &self.scene
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn fixed_quality(&self) -> bool {
        self.fixed_quality
    }
}

/// 预热四秒并至少跑满一百帧。默认采样五秒，帧时日志在采样结束后写出。
pub fn collect(
    mut bench: ResMut<Benchmark>,
    time: Res<Time<Real>>,
    frame: Res<FrameCount>,
    window: Single<(Entity, &Window), With<PrimaryWindow>>,
    mut occlusion: MessageReader<WindowOccluded>,
    cameras: Query<&Camera>,
    mut exit: MessageWriter<AppExit>,
    mut commands: Commands,
) {
    let (window_id, window) = window.into_inner();
    for event in occlusion.read().filter(|event| event.window == window_id) {
        bench.occluded = event.occluded;
    }
    let dt = time.delta_secs_f64() * 1_000.;
    bench.ready += 1;
    if time.elapsed_secs_f64() - bench.phase_start < bench.warmup_seconds || bench.ready < 100 || dt <= 0. {
        return;
    }
    bench.times.push(dt);
    bench.elapsed_ms += dt;
    if bench.frame_log.is_some() {
        if bench.log_anchor.is_none() {
            let since_tick = time.last_update().unwrap().elapsed();
            let now = (SystemTime::now() - since_tick).duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
            bench.log_anchor = Some((now, time.elapsed_secs_f64()));
        }
        let occluded = bench.occluded;
        bench.frame_rows.push((frame.0, dt, cameras.iter().filter(|cam| cam.is_active).count(), window.focused, occluded));
    }
    if bench.elapsed_ms >= bench.duration_ms || bench.times.len() >= (bench.duration_ms * 0.48) as usize {
        if let (Some(path), Some((anchor_ns, anchor_elapsed))) = (&bench.frame_log, bench.log_anchor) {
            let path = if let Some(pair) = &bench.shader_pair {
                path.with_extension(format!("{}-{}.csv", pair.phase + 1, pair.label()))
            } else {
                path.clone()
            };
            let mut writer = std::fs::File::create(&path)
                .unwrap_or_else(|err| panic!("不能写入帧时日志 {}：{err}", path.display()));
            writeln!(writer, "# anchor_ns={anchor_ns},anchor_elapsed={anchor_elapsed:.9}").unwrap();
            writeln!(writer, "# window_position={:?}", window.position).unwrap();
            writeln!(writer, "frame,dt_ms,active_views,focused,occluded").unwrap();
            for (index, dt, active, focused, occluded) in &bench.frame_rows {
                writeln!(writer, "{index},{dt:.6},{active},{focused},{occluded}").unwrap();
            }
        }
        bench.times.sort_unstable_by(f64::total_cmp);
        let n = bench.times.len();
        let mean = bench.elapsed_ms / n as f64;
        let active = cameras.iter().filter(|camera| camera.is_active).count();
        if let Some(pair) = &bench.shader_pair {
            println!("BENCH_SHADER {} {}", pair.phase + 1, pair.label());
        }
        println!(
            "BENCH {} {}x{} {:?} {:?} {n} frames {active} views {:.2} FPS mean {mean:.3} ms p50 {:.3} ms p95 {:.3} ms",
            bench.scene,
            window.physical_width(),
            window.physical_height(),
            window.present_mode,
            bench.mode,
            1000. / mean,
            bench.times[n / 2],
            bench.times[(n - 1) * 95 / 100],
        );
        if bench.shader_pair.as_mut().is_some_and(|pair| pair.advance(&mut commands)) {
            bench.times.clear();
            bench.ready = 0;
            bench.elapsed_ms = 0.;
            bench.phase_start = time.elapsed_secs_f64();
            bench.frame_rows.clear();
            bench.log_anchor = None;
            return;
        }
        exit.write(AppExit::Success);
    }
}
