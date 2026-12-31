//! 场景包：清单、地形高度、模型支撑面与网格换算。
//!
//! 文件怎么读、地表颜色贴图实际放在哪里由游戏侧给出，引擎只校验清单与高度并提供查询。
use crate::collision::Models;
use crate::gate_anim::Gate;
use crate::river::River;
use crate::scene::MAX_TERRAIN_LAYERS;
use crate::terrain::height as grid_height;
use bevy::prelude::*;
use serde::Deserialize;
use std::io;

/// 场景清单里的一批地物。`shader` 是原资源记录的着色器名，外观分类由游戏侧按场景与贴图给出。
#[derive(Deserialize)]
pub struct Batch {
    pub gate: Option<Gate>,
    pub moving_gate: Option<i64>,
    pub cutoff: Option<f32>,
    pub shader: Option<String>,
    pub texture: u32,
    pub mode: String,
    pub vertices: usize,
    pub indices: usize,
    pub water: Option<River>,
}

/// 场景的高度网格、尺寸与原点。
#[derive(Deserialize)]
pub struct Layout {
    #[serde(alias = "height_grid")]
    pub grid: [usize; 2],
    pub size: [f32; 2],
    pub origin: [f32; 3],
    pub spawn: Option<[f32; 3]>,
}

/// 场景清单：地物批次、地表层缩放、布局与场景雾。
#[derive(Deserialize)]
pub struct Map {
    pub batches: Vec<Batch>,
    pub scales: Vec<f32>,
    pub scales_y: Option<Vec<f32>>,
    #[serde(flatten)]
    pub layout: Layout,
    pub fog: Option<SceneFog>,
}

/// 清单里的场景雾参数。
#[derive(Deserialize)]
pub struct SceneFog {
    pub enabled: bool,
    pub color: [f32; 4],
    #[serde(default)]
    pub mode: u8,
    #[serde(default)]
    pub density: f32,
    pub start: f32,
    pub end: f32,
}

/// 场景包的文件来源。增强成品与原始资源不在同一目录时，由游戏侧决定查哪一份。
pub trait Files {
    /// 资源提供方明确声明运行表格式，损坏时不切换读取方式。
    fn binary_tables(&self) -> bool { false }
    fn read(&self, prefix: &str, file: &str) -> io::Result<Vec<u8>>;
    fn size(&self, prefix: &str, file: &str) -> io::Result<u64>;
    /// 地表颜色贴图实际所在的目录与文件名。
    fn ground(&self, prefix: &str) -> (String, String);
}

/// 一份已校验的场景包。
#[derive(Resource)]
pub struct ScenePack<H = Vec<f32>> {
    pub prefix: String,
    pub map: Map,
    pub heights: H,
    pub models: Models,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    mesh_ground: bool,
    #[serde(flatten)]
    map: Map,
}

impl ScenePack {
    /// 读取并校验场景包。`online` 时一并读取模型支撑面，离线预览不带。
    pub fn load(prefix: &str, scene: &str, online: bool, files: &impl Files) -> io::Result<Self> {
        Self::load_with_heights(prefix, scene, online, files, None)
    }
}

impl<H: AsRef<[f32]> + From<Vec<f32>>> ScenePack<H> {
    /// 地面由场景网格承载，保留高度与碰撞查询，不创建分层地表材质。
    pub fn mesh_ground(&self) -> bool {
        self.map.scales.is_empty()
    }

    /// 复用同一场景的已解码高度，未提供时从场景包读取。核对二维格数和全部样本。
    pub fn load_with_heights(prefix: &str, scene: &str, online: bool, files: &impl Files, shared: Option<([usize; 2], H)>) -> io::Result<Self> {
        let raw = files.read(prefix, "map.json")?;
        let Manifest { mesh_ground, map } = if files.binary_tables() {
            bevy_mmo_core::runtime_table::decode(&raw)?
        } else {
            serde_json::from_slice(&raw).map_err(io::Error::other)?
        };
        drop(raw);
        let layout = &map.layout;
        if layout.grid.iter().any(|&n| !(2..=4097).contains(&n))
            || layout.size.iter().any(|&n| !n.is_finite() || n <= 0.)
            || layout.origin.iter().any(|n| !n.is_finite())
            || mesh_ground != map.scales.is_empty()
            || map.scales.len() > MAX_TERRAIN_LAYERS
            || mesh_ground && !map.batches.iter().any(|b| b.water.is_none() && b.vertices >= 3 && b.indices >= 3)
            || map.scales.iter().any(|&n| !n.is_finite() || n <= 0.)
            || map.scales_y.as_ref().is_some_and(|scales| scales.len() != map.scales.len() || scales.iter().any(|&n| !n.is_finite() || n <= 0.))
        {
            return Err(io::Error::other(format!("场景 {scene} 的地形网格、尺寸或地表层配置无效")));
        }
        let heights = if let Some((grid, values)) = shared {
            if grid != layout.grid || values.as_ref().len() != grid[0] * grid[1] || !values.as_ref().iter().all(|v| v.is_finite()) {
                return Err(io::Error::other(format!("场景 {scene} 共享高度 {:?} 长度 {} 与网格 {:?} 不符", grid, values.as_ref().len(), layout.grid)));
            }
            values
        } else {
            let raw = files.read(prefix, "height.bin")?;
            H::from(crate::height_field::decode(&raw, layout.grid)
                .map_err(|e| io::Error::other(format!("场景 {scene} {e}")))?)
        };
        // 地物网格在生成场景时逐批读取并校验，批头决定顶点步长与索引宽度，
        // 这里不再按固定步长推算总长度。
        if mesh_ground {
            if files.size(prefix, "scenery.bin")? == 0 {
                return Err(io::Error::other(format!("场景 {scene} 缺少地面网格数据")));
            }
        } else {
            let (dir, file) = files.ground(prefix);
            files.size(&dir, &file)?;
            files.size(prefix, "weights.png")?;
            files.size(prefix, "land_light.png")?;
        }
        files.size(prefix, "prop_light.png")?;
        let models = if online {
            let grid = layout.size.map(|n| (n * 2.) as usize);
            Models::read(&files.read(prefix, "walls.bin")?, &files.read(prefix, "surfaces.bin")?, grid)?
        } else {
            default()
        };
        Ok(Self { prefix: prefix.to_owned(), map, heights, models })
    }

    pub fn layout_prefix(&self) -> &str {
        &self.prefix
    }

    pub fn height_field(&self) -> (&[f32], [usize; 2]) {
        (self.heights.as_ref(), self.map.layout.grid)
    }

    pub fn fog(&self) -> Option<&SceneFog> {
        self.map.fog.as_ref().filter(|fog| fog.enabled)
    }

    pub fn start(&self) -> Vec2 {
        let layout = &self.map.layout;
        if let Some([x, _, z]) = layout.spawn { Vec2::new(x, z) } else { self.min() + self.size() * 0.5 }
    }

    pub fn min(&self) -> Vec2 {
        Vec2::new(self.map.layout.origin[0], self.map.layout.origin[2])
    }

    pub fn size(&self) -> Vec2 {
        Vec2::from_array(self.map.layout.size)
    }

    /// 地形高度。
    pub fn height(&self, position: Vec2) -> f32 {
        let grid = self.map.layout.grid;
        let max = Vec2::new((grid[0] - 1) as f32, (grid[1] - 1) as f32);
        grid_height(self.heights.as_ref(), grid, (position - self.min()) / self.size() * max)
    }

    /// 角色脚下的支撑面高度，不低于地形。
    pub fn actor_height(&self, position: Vec2) -> f32 {
        let terrain = self.height(position);
        self.models.floor(position, terrain).max(terrain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Memory(HashMap<String, Vec<u8>>);

    impl Files for Memory {
        fn read(&self, prefix: &str, file: &str) -> io::Result<Vec<u8>> {
            self.0.get(&format!("{prefix}/{file}")).cloned().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        }
        fn size(&self, prefix: &str, file: &str) -> io::Result<u64> {
            Ok(self.read(prefix, file)?.len() as u64)
        }
        fn ground(&self, prefix: &str) -> (String, String) {
            (prefix.to_owned(), "ground.png".to_owned())
        }
    }

    /// 一份 2×2 网格、10 米见方的场景包，高度按行排成 1、2、3、4。
    fn pack(grid: [usize; 2], size: [f32; 2], heights: &[f32]) -> Memory {
        let manifest = serde_json::json!({
            "batches": [],
            "scales": [1.0],
            "grid": grid,
            "size": size,
            "origin": [100.0, 0.0, 200.0],
            "fog": { "enabled": true, "color": [0.1, 0.2, 0.3, 1.0], "start": 5.0, "end": 50.0 },
        });
        let mut files = HashMap::new();
        files.insert("scene/map.json".to_owned(), serde_json::to_vec(&manifest).unwrap());
        files.insert("scene/height.bin".to_owned(), heights.iter().flat_map(|h| h.to_le_bytes()).collect());
        for file in ["ground.png", "weights.png", "land_light.png", "prop_light.png"] {
            files.insert(format!("scene/{file}"), vec![0; 4]);
        }
        Memory(files)
    }

    #[test]
    fn shared_grid_does_not_read_or_copy_height_file() {
        use std::sync::Arc;
        let mut files = pack([2, 3], [1., 2.], &[]);
        files.0.remove("scene/height.bin");
        let heights: Arc<[f32]> = vec![0.; 6].into();
        let load = |grid| ScenePack::load_with_heights("scene", "共享", false, &files, Some((grid, heights.clone())));
        let scene = load([2, 3]).unwrap();
        assert!(Arc::ptr_eq(&heights, &scene.heights));
        assert!(load([3, 2]).is_err());
    }

    #[test]
    fn load_checks_the_manifest_and_the_height_bytes() {
        let ok = pack([2, 2], [10., 10.], &[1., 2., 3., 4.]);
        let scene = ScenePack::load("scene", "测试", false, &ok).expect("场景包应通过校验");
        assert_eq!(scene.height_field(), (&[1., 2., 3., 4.][..], [2, 2]));
        assert_eq!(scene.min(), Vec2::new(100., 200.));
        assert_eq!(scene.size(), Vec2::splat(10.));
        assert_eq!(scene.start(), Vec2::new(105., 205.));
        assert_eq!(scene.fog().map(|fog| fog.end), Some(50.));

        let short = pack([2, 2], [10., 10.], &[1., 2., 3.]);
        assert!(ScenePack::load("scene", "测试", false, &short).is_err(), "高度字节数与网格不符应报错");
        let grid = pack([1, 1], [10., 10.], &[1., 2., 3., 4.]);
        assert!(ScenePack::load("scene", "测试", false, &grid).is_err(), "网格小于 2 应报错");
        let size = pack([2, 2], [0., 10.], &[1., 2., 3., 4.]);
        assert!(ScenePack::load("scene", "测试", false, &size).is_err(), "尺寸非正应报错");
        let infinite = pack([2, 2], [10., 10.], &[1., 2., 3., f32::NAN]);
        assert!(ScenePack::load("scene", "测试", false, &infinite).is_err(), "非有限高度应报错");
    }

    #[test]
    fn missing_pack_files_are_reported() {
        let mut files = pack([2, 2], [10., 10.], &[1., 2., 3., 4.]);
        files.0.remove("scene/land_light.png");
        let error = ScenePack::load("scene", "测试", false, &files).err().expect("缺少地物光照图应报错");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn mesh_ground_requires_an_explicit_manifest_and_real_geometry() {
        let mut files = pack([2, 2], [10., 10.], &[1., 2., 3., 4.]);
        let mut json: serde_json::Value = serde_json::from_slice(&files.0["scene/map.json"]).unwrap();
        let load = |files: &mut Memory, manifest: &serde_json::Value| {
            files.0.insert("scene/map.json".into(), serde_json::to_vec(manifest).unwrap());
            ScenePack::load("scene", "网格地面", false, files)
        };
        json["mesh_ground"] = true.into();
        assert!(load(&mut files, &json).is_err());
        json["scales"] = serde_json::json!([]);
        assert!(load(&mut files, &json).is_err());
        json["batches"] = serde_json::json!([{"mode":"opaque","texture":1,"vertices":3,"indices":3}]);
        for name in ["ground.png", "land_light.png", "weights.png"] {
            files.0.remove(&format!("scene/{name}"));
        }
        assert!(load(&mut files, &json).is_err());
        files.0.insert("scene/scenery.bin".into(), vec![1; 96]);
        let scene = load(&mut files, &json).unwrap();
        assert!(scene.mesh_ground());
        assert_eq!(scene.height(scene.min()), 1.);
        assert!(ScenePack::load("scene", "网格地面", true, &files).is_err());
        json["mesh_ground"] = false.into();
        assert!(load(&mut files, &json).is_err());
        json["mesh_ground"] = true.into();
        files.0.remove("scene/prop_light.png");
        assert!(load(&mut files, &json).is_err());
    }

    #[test]
    fn height_interpolates_inside_the_layout() {
        let files = pack([2, 2], [10., 10.], &[1., 2., 3., 4.]);
        let scene = ScenePack::load("scene", "测试", false, &files).expect("场景包应通过校验");
        assert_eq!(scene.height(Vec2::new(100., 200.)), 1.);
        assert_eq!(scene.height(Vec2::new(110., 210.)), 4.);
        assert_eq!(scene.actor_height(Vec2::new(105., 205.)), scene.height(Vec2::new(105., 205.)));
    }
}
