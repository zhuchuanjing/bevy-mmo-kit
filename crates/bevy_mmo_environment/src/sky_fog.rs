//! 地图切换时的天空盒、清屏色、雾与区域雾。
//!
//! 场景镜头文件的头部参数、天空贴图与分区图由游戏侧给出，引擎负责装到主相机上、
//! 按需写进雾基线，并在地图标识变化时重载区域雾。
use crate::{area_fog::AreaFog, environment::FogBaseline};
use bevy::{light::Skybox, prelude::*};

/// 场景的雾参数：颜色与线性雾的起止距离。原始数值原样保留，雾基线不经过颜色换算。
#[derive(Clone, Copy, Debug)]
pub struct SceneFog {
    pub rgb: [f32; 3],
    pub alpha: f32,
    pub start: f32,
    pub end: f32,
}

impl SceneFog {
    /// 解析场景镜头文件头部的 24 字节小端参数：红、绿、蓝、透明度、起始距离、结束距离。
    pub fn read(header: &[u8]) -> Option<Self> {
        let values: Vec<f32> = header.get(..24)?.chunks_exact(4).map(|v| f32::from_le_bytes(v.try_into().unwrap())).collect();
        let [r, g, b, alpha, start, end]: [f32; 6] = values.try_into().ok()?;
        Some(Self { rgb: [r, g, b], alpha, start, end })
    }

    pub fn color(&self) -> Color {
        Color::srgba(self.rgb[0], self.rgb[1], self.rgb[2], self.alpha)
    }

    /// 雾基线 `[红, 绿, 蓝, 起始距离, 结束距离]`。
    pub fn baseline(&self) -> [f32; 5] {
        [self.rgb[0], self.rgb[1], self.rgb[2], self.start, self.end]
    }
}

/// 一次地图切换要装到主相机上的天空与雾。
pub struct SceneSkyFog {
    /// 相机清屏色。
    pub clear: Color,
    /// 地图天空盒，没有天空盒的地图传空。
    pub sky: Option<Skybox>,
    pub fog: SceneFog,
}

/// 把清屏色、天空与雾装到相机上；`baseline` 为 `Some` 时写入雾基线，`None` 时保留现有基线。
pub fn install(
    commands: &mut Commands,
    camera: Entity,
    view: &mut Camera,
    clear: Color,
    sky: Option<Skybox>,
    fog: DistanceFog,
    baseline: Option<[f32; 5]>,
) {
    view.clear_color = ClearColorConfig::Custom(clear);
    let mut entity = commands.entity(camera);
    match sky {
        Some(sky) => {
            entity.insert(sky);
        }
        None => {
            entity.remove::<Skybox>();
        }
    }
    entity.insert(fog);
    if let Some(baseline) = baseline {
        commands.insert_resource(FogBaseline(baseline));
    }
}

/// 把场景镜头文件的天空、清屏色与线性雾装到相机上，并写入雾基线。
pub fn apply(commands: &mut Commands, camera: Entity, view: &mut Camera, sky_fog: SceneSkyFog) {
    install(
        commands,
        camera,
        view,
        sky_fog.clear,
        sky_fog.sky,
        DistanceFog {
            color: sky_fog.fog.color(),
            falloff: FogFalloff::Linear { start: sky_fog.fog.start, end: sky_fog.fog.end },
            ..default()
        },
        Some(sky_fog.fog.baseline()),
    );
}

/// 区域雾的切换状态。标识由游戏侧给出，引擎只比较它是否变化。
#[derive(Resource)]
pub struct AreaFogState {
    key: i64,
    inner: AreaFog,
}

impl AreaFogState {
    /// 进入地图：`cells` 是 256×256 分区图，`zones` 按分区编号给出雾参数，`initial` 是进图取值。
    pub fn enter(key: i64, cells: Vec<u8>, zones: Vec<[f32; 5]>, initial: [f32; 5]) -> Result<Self, String> {
        Ok(Self { key, inner: AreaFog::new(cells, zones, initial)? })
    }

    pub fn key(&self) -> i64 {
        self.key
    }

    /// 进图取值。
    pub fn initial(&self) -> [f32; 5] {
        self.inner.initial()
    }

    /// 每帧调用。标识变化时用 `load` 重载分区图与雾表，沿用当前的进图取值写进 `baseline`；
    /// 否则按所在分区推进，过渡期间把当前值写进 `baseline`。
    pub fn sync(
        &mut self,
        key: i64,
        uv: Vec2,
        dt: f32,
        load: impl FnOnce(i64) -> Result<(Vec<u8>, Vec<[f32; 5]>), String>,
        baseline: &mut [f32; 5],
    ) -> Result<(), String> {
        if key != self.key {
            let (cells, zones) = load(key)?;
            let initial = self.inner.initial();
            self.inner = AreaFog::new(cells, zones, initial)?;
            self.key = key;
            *baseline = initial;
            return Ok(());
        }
        if let Some(value) = self.inner.tick(uv, dt) {
            *baseline = value;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::world::CommandQueue;

    fn header(values: [f32; 6]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn scene_fog_reads_the_header_and_keeps_the_raw_values() {
        let raw = header([0.1, 0.2, 0.3, 0.4, 5., 50.]);
        let fog = SceneFog::read(&raw).expect("24 字节头应可解析");
        assert_eq!(fog.baseline(), [0.1, 0.2, 0.3, 5., 50.]);
        assert_eq!(fog.color(), Color::srgba(0.1, 0.2, 0.3, 0.4));
        assert!(SceneFog::read(&raw[..23]).is_none());
        // 头部之后的字节不影响解析。
        let mut longer = raw.clone();
        longer.extend_from_slice(&[0; 9]);
        assert_eq!(SceneFog::read(&longer).unwrap().baseline(), fog.baseline());
    }

    #[test]
    fn apply_sets_the_camera_sky_fog_and_baseline() {
        let mut world = World::new();
        let camera = world.spawn_empty().id();
        let fog = SceneFog::read(&header([0.1, 0.2, 0.3, 1., 5., 50.])).unwrap();
        let sky = Skybox { image: None, brightness: 1100., ..default() };

        let mut queue = CommandQueue::default();
        let mut view = Camera::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            apply(&mut commands, camera, &mut view, SceneSkyFog { clear: Color::srgb(0.5, 0.5, 0.5), sky: Some(sky), fog });
        }
        queue.apply(&mut world);

        assert!(matches!(view.clear_color, ClearColorConfig::Custom(color) if color == Color::srgb(0.5, 0.5, 0.5)));
        assert_eq!(world.get::<Skybox>(camera).map(|sky| sky.brightness), Some(1100.));
        let distance = world.get::<DistanceFog>(camera).expect("应装上线性雾");
        assert_eq!(distance.color, fog.color());
        assert!(matches!(&distance.falloff, FogFalloff::Linear { start, end } if *start == 5. && *end == 50.));
        assert_eq!(world.resource::<FogBaseline>().0, [0.1, 0.2, 0.3, 5., 50.]);

        // 没有天空盒的地图移除上一张图的反射天空。
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            apply(&mut commands, camera, &mut view, SceneSkyFog { clear: fog.color(), sky: None, fog });
        }
        queue.apply(&mut world);
        assert!(world.get::<Skybox>(camera).is_none());
        assert_eq!(world.get::<DistanceFog>(camera).map(|fog| fog.color), Some(fog.color()));
    }

    #[test]
    fn install_keeps_the_given_falloff_and_skips_the_baseline() {
        let mut world = World::new();
        let camera = world.spawn_empty().id();
        let clear = Color::srgb(0.3, 0.4, 0.5);
        let exponential = || DistanceFog {
            color: clear,
            falloff: FogFalloff::ExponentialSquared { density: 0.012 },
            ..default()
        };
        let mut queue = CommandQueue::default();
        let mut view = Camera::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            let sky = Skybox { image: None, brightness: 900., ..default() };
            install(&mut commands, camera, &mut view, clear, Some(sky), exponential(), None);
        }
        queue.apply(&mut world);
        assert!(matches!(view.clear_color, ClearColorConfig::Custom(color) if color == clear));
        assert_eq!(world.get::<Skybox>(camera).map(|sky| sky.brightness), Some(900.));
        assert!(world.get_resource::<FogBaseline>().is_none(), "不写雾基线时不应插入资源");

        // 空天空盒移除上一张图的天空；非线性雾原样装上，基线仍不写。
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            install(&mut commands, camera, &mut view, clear, None, exponential(), None);
        }
        queue.apply(&mut world);
        assert!(world.get::<Skybox>(camera).is_none());
        let distance = world.get::<DistanceFog>(camera).expect("应装上雾");
        assert_eq!(distance.color, clear);
        assert!(matches!(&distance.falloff, FogFalloff::ExponentialSquared { density } if *density == 0.012));
        assert!(world.get_resource::<FogBaseline>().is_none(), "不写雾基线时不应插入资源");

        // 需要基线时按调用方给出的值写入。
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            let fog = DistanceFog { color: clear, falloff: FogFalloff::Linear { start: 10., end: 90. }, ..default() };
            install(&mut commands, camera, &mut view, clear, None, fog, Some([0.3, 0.4, 0.5, 10., 90.]));
        }
        queue.apply(&mut world);
        assert_eq!(world.resource::<FogBaseline>().0, [0.3, 0.4, 0.5, 10., 90.]);
    }

    #[test]
    fn area_fog_reloads_on_a_new_key_and_keeps_the_entry_value() {
        let initial = [0.1, 0.2, 0.3, 50., 250.];
        let mut cells = vec![0; 256 * 256];
        cells[64 * 256 + 192] = 1;
        let zones = vec![[0.6, 0.5, 0.4, 60., 200.], [0.3, 0.2, 0.5, 5., 100.]];
        let mut state = AreaFogState::enter(1, cells.clone(), zones.clone(), initial).unwrap();
        let mut baseline = initial;
        let city = Vec2::new(0.25, 0.75);

        state.sync(1, city, 1., |_| unreachable!("标识未变不应重载"), &mut baseline).unwrap();
        state.sync(1, city, 0.1, |_| unreachable!("标识未变不应重载"), &mut baseline).unwrap();
        assert_eq!(baseline, initial, "进图第一秒按进图取值过渡");
        state.sync(1, city, 3., |_| unreachable!("标识未变不应重载"), &mut baseline).unwrap();
        assert_eq!(baseline, zones[0]);

        // 换图：重载分区图与雾表，进图取值沿用上一张图。
        let mut other = vec![0; 256 * 256];
        other[0] = 1;
        state.sync(2, city, 0.5, |key| {
            assert_eq!(key, 2);
            Ok((other.clone(), zones.clone()))
        }, &mut baseline).unwrap();
        assert_eq!(state.key(), 2);
        assert_eq!(baseline, initial, "重载后先写进图取值");
        assert_eq!(state.initial(), initial);

        // 分区图无效时报错，状态保持不变。
        let error = state.sync(3, city, 0.1, |_| Ok((vec![0; 10], zones.clone())), &mut baseline).unwrap_err();
        assert!(error.contains("分区图尺寸不符"), "{error}");
        assert_eq!(state.key(), 2);
    }
}
