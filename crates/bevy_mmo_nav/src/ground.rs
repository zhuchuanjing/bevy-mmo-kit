//! 地面与路线跟踪：地图高度表、阻挡、模型支撑面、动态机关与绕行缓存。
//!
//! 地图数据由游戏侧按自己的资源目录读取后经 `Parts` 交给这里。引擎不解释地图编号、
//! 不读任何游戏的资源，也不链接游戏自己的寻路实现：目标格不可达时的落点修正由调用方
//! 通过 `approach_with` 的闭包给出。
mod pages;
use bevy_mmo_camera::camera_probe::{HeightGrid, Occluders};
use bevy_mmo_terrain::collision::{Blocking, Models};
use bevy_mmo_terrain::gate_frames::Gates;
use bevy::prelude::*;
use std::{collections::VecDeque, io, sync::Mutex};

/// 目标格不可达时的落点修正：在整米格上给出可达落点，格边长按 `[x, z]` 给出，
/// 返回空按不可达处理。经典版接的是原版 AStar，引擎不链接任何游戏的搜索实现。
pub type Exact = fn(&[u8], [usize; 2], Vec2, Vec2) -> Option<Vec2>;

/// 一张地图的全部地面数据。
pub struct Parts {
    /// 地图编号，引擎只原样携带，不解释。
    pub map: i32,
    /// 地图边长（米），阻挡按它建半米格。
    pub size: [usize; 2],
    /// 高度表的格点数。
    pub grid: [usize; 2],
    /// 高度表原点在世界坐标中的位置。
    pub origin: Vec2,
    /// 高度表覆盖的世界范围（米）。
    pub extent: Vec2,
    /// 高度表，索引为 x * grid[1] + y。
    pub surface: Vec<f32>,
    pub blocking: Blocking,
    pub models: Models,
    pub gates: Option<Gates>,
    /// 点击落点修正，没有原版搜索实现时为空。
    pub exact: Option<Exact>,
    /// 悬空地图：没有模型支撑面的位置不能站人。
    pub suspended: bool,
    /// 站立高度不低于地表。经典版取模型支撑面与地表的较大者，萌战神只取模型支撑面。
    pub terrain_floor: bool,
}

/// 当前地图的地面：高度查询、通行判定、机关碰撞与绕行缓存。
#[derive(Resource)]
pub struct Ground {
    window: pages::Window,
    pub size: [usize; 2],
    grid: [usize; 2],
    origin: Vec2,
    extent: Vec2,
    routes: Mutex<VecDeque<(Vec2, Vec2, f32, Vec<Vec2>)>>,
    blocking: Blocking,
    models: Models,
    gates: Option<Gates>,
    exact: Option<Exact>,
    suspended: bool,
    terrain_floor: bool,
    pub surface: std::sync::Arc<[f32]>,
    pub map: i32,
}

impl Ground {
    pub fn new(parts: Parts) -> Self {
        let Parts { map, size, grid, origin, extent, surface, blocking, models, gates, exact, suspended, terrain_floor } = parts;
        Self { window: default(), size, grid, origin, extent, routes: default(), blocking, models, gates, exact, suspended, terrain_floor, surface: surface.into(), map }
    }

    /// 只在世界范围和格点布局完全相同时共享高度场。
    pub fn shared_heights(&self, grid: [usize; 2], origin: Vec2, extent: Vec2) -> io::Result<std::sync::Arc<[f32]>> {
        if grid != self.grid || origin != self.origin || extent != self.extent {
            return Err(io::Error::other(format!("地图 {} 高度网格、原点或范围不符 {:?} {:?} {:?}", self.map, grid, origin, extent)));
        }
        Ok(self.surface.clone())
    }

    /// 动态机关。地图数据里没有机关时为空。
    pub fn gates_mut(&mut self) -> Option<&mut Gates> {
        self.gates.as_mut()
    }

    /// 把机关当前姿态写回阻挡与模型碰撞面。姿态变化时清空绕行缓存。
    pub fn apply_gates(&mut self) -> io::Result<bool> {
        let Some(gates) = self.gates.as_mut() else { return Ok(false) };
        let changed = gates.apply(&mut self.blocking, &mut self.models, self.size)?;
        if changed {
            self.forget_routes();
        }
        Ok(changed)
    }

    /// 换一张同尺寸的地图：只替换阻挡并清空绕行缓存。
    pub fn switch_map(&mut self, blocking: Blocking, map: i32) {
        self.window = default();
        self.blocking = blocking;
        self.map = map;
        self.forget_routes();
    }

    pub fn forget_routes(&mut self) {
        self.routes.get_mut().unwrap().clear();
    }

    /// 绕行缓存条数，切换地图或更新机关后应为零。
    pub fn cached_routes(&self) -> usize {
        self.routes.lock().unwrap().len()
    }

    pub fn gate_pose(&self, object: i64) -> Option<Transform> {
        self.gates.as_ref()?.pose(object)
    }

    /// 镜头探针：地图高度表与机关当前姿态都由这里提供。
    pub fn probe(&self, solids: &Occluders, origin: Vec3, eye: Vec3) -> Option<Vec3> {
        let [nx, nz] = self.grid;
        let unit = self.extent / Vec2::new((nx - 1) as f32, (nz - 1) as f32);
        let grid = HeightGrid { heights: &self.surface, grid: self.grid, origin: self.origin, unit };
        solids.eye(origin, eye, &grid, |object| self.gate_pose(object))
    }

    /// 高度表本身的高度，三角面插值与引擎地形的切分一致。
    pub fn terrain_height(&self, p: Vec2) -> f32 {
        let [nx, nz] = self.grid;
        let limit = Vec2::new((nx - 1) as f32, (nz - 1) as f32);
        bevy_mmo_terrain::terrain::height(&self.surface, self.grid, (p - self.origin) / self.extent * limit)
    }

    // 以渲染地表和当前模型的实际支撑面为准。旧高度表同时采到了桥下河床和城门屋顶。
    pub fn elevation(&self, p: Vec2) -> f32 {
        let terrain = self.terrain_height(p);
        let floor = self.models.floor(p, terrain);
        if self.terrain_floor { floor.max(terrain) } else { floor }
    }

    /// 角色能否站在 `p`。
    pub fn valid(&self, p: Vec2) -> bool {
        self.clear(p, p)
    }

    /// 站人高度：不可通行或悬空地图上没有支撑面时为空。
    pub fn stand(&self, p: Vec2) -> Option<f32> {
        if !self.region_ready(p) || !self.valid(p) || (self.suspended && !self.models.has_support(p)) {
            return None;
        }
        Some(self.elevation(p))
    }

    /// 支撑面高度与法线，供角色贴地与摆放地物使用。判定与 `stand` 相同。
    pub fn support(&self, p: Vec2) -> Option<(f32, Vec3)> {
        if !self.region_ready(p) || !self.valid(p) || (self.suspended && !self.models.has_support(p)) {
            return None;
        }
        let terrain = self.terrain_height(p);
        let normal = Models::terrain_normal(&self.surface, self.grid, self.origin, self.extent, p);
        Some(self.models.support(p, terrain, normal))
    }

    /// 射线落点，只求落点，不对落点作通路或角色位置修正。
    pub fn pick(&self, ray: Ray3d, max_distance: f32) -> Option<Vec3> {
        self.models.pick_ground(ray, max_distance, &self.surface, self.grid, self.origin, self.extent)
    }

    pub fn clear(&self, a: Vec2, b: Vec2) -> bool {
        self.blocking.grid().clear(a.to_array(), b.to_array())
    }

    // 游戏服对敌方目标按 NPC 的有向边判定，玩家走路仍用原网格。
    pub fn attack_clear(&self, a: Vec2, b: Vec2) -> bool {
        self.blocking.npc_grid().clear(a.to_array(), b.to_array())
    }

    // 与客户端判定已走到拐点的 4 厘米范围一致，避免分帧走过墙角时偏进相邻阻挡格。
    const CORNER_CLEARANCE: f64 = 0.04;

    fn route_clear(&self, a: Vec2, b: Vec2) -> bool {
        self.blocking.grid().route_clear(a.to_array(), b.to_array(), Self::CORNER_CLEARANCE)
    }

    /// 走到 `to` 附近 `range` 米内的路线，节点从终点到起点。目标格不可达时按 `Parts::exact`
    /// 修正落点，没有修正器则按不可达处理。
    pub fn approach_range(&self, from: Vec2, to: Vec2, range: f32) -> Vec<Vec2> {
        if !from.is_finite() || !to.is_finite() || from.distance(to) <= range {
            return vec![];
        }
        if self.route_clear(from, to) {
            return vec![to];
        }
        // 缓存精确起终点及交互距离。对话、采集等直接搜索可进入交互范围的半米格。
        let mut cache = self.routes.lock().unwrap();
        if let Some((_, _, _, path)) = cache.iter().rev().find(|(a, b, r, _)| *a == from && *b == to && *r == range) {
            return path.clone();
        }
        let mut goal = to;
        if range == 0. {
            let reachable = self.blocking.grid().reachable(from.to_array());
            let cell = (to * 2.).floor().as_ivec2();
            // 半米格按 x * (z 向格数) + z 编号。
            let (stride, columns) = (2 * self.size[1] as i32, 2 * self.size[0] as i32);
            if cell.x < 0 || cell.y < 0 || cell.x >= columns || cell.y >= stride {
                return vec![];
            }
            if !reachable[(cell.x * stride + cell.y) as usize] {
                let cells = self.blocking.route_cells(&reachable);
                let Some(adjusted) = self.exact.and_then(|exact| exact(&cells, self.size, from, to)) else { return vec![] };
                goal = adjusted;
            }
        }
        let path = self.detour(from, goal, (range - 0.1).max(0.));
        if cache.len() >= 256 {
            cache.pop_front();
        }
        cache.push_back((from, to, range, path.clone()));
        path
    }

    pub fn detour(&self, from: Vec2, to: Vec2, range: f32) -> Vec<Vec2> {
        self.blocking.grid().route_with_clearance(from.to_array(), to.to_array(), range, Self::CORNER_CLEARANCE)
            .into_iter().map(Vec2::from_array).collect()
    }

    /// 角色滑到墙角后，从实际站位重新寻找拐点，保留原路线终点。
    pub fn reroute_stalled(&self, from: Vec2, path: &mut Vec<Vec2>) -> bool {
        let Some(&goal) = path.first() else { return false };
        let route = self.detour(from, goal, 0.);
        if route.is_empty() || route == *path {
            return false;
        }
        *path = route;
        true
    }

    pub fn step(&self, p: Vec2, delta: Vec2) -> Vec2 {
        self.blocking.step(p, delta, &self.models, |pos| self.elevation(pos))
    }
}

/// 路线跟踪：沿已验证的绕行节点前进，缓存上一次绕行并在目标或地图变化时重算；
/// 连续两秒没有离开原地判定为被挡住。
#[derive(Default)]
pub struct Trace {
    origin: Vec2,
    next: f32,
    detour: Option<(i32, Vec2, Vec2, f32, Vec<Vec2>)>,
}

impl Trace {
    pub fn detour(&mut self, map: &Ground, from: Vec2, to: Vec2, range: f32) -> Vec<Vec2> {
        if let Some((id, start, goal, radius, path)) = &mut self.detour
            && *id == map.map
            && *goal == to
            && *radius == range
        {
            while path.last().is_some_and(|p| p.distance_squared(from) <= 0.04 * 0.04) {
                path.pop();
            }
            if path.last().is_some_and(|&p| map.route_clear(from, p)) || path.is_empty() && *start == from {
                return path.clone();
            }
        }
        let path = map.detour(from, to, range);
        self.detour = Some((map.map, from, to, range, path.clone()));
        path
    }

    pub fn reset(&mut self, position: Vec2, now: f32) {
        self.origin = position;
        self.next = now + 2.;
    }

    pub fn blocking(&mut self, position: Vec2, now: f32) -> bool {
        if now < self.next {
            return false;
        }
        let distance = self.origin.distance_squared(position);
        self.reset(position, now);
        distance < 2.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 4×4 米地图，高度表 3×3。`wall` 为真时 x = 2 米整列不可通行。
    fn ground(map: i32, wall: bool, exact: Option<Exact>) -> Ground {
        let mut raw = vec![0u8; 8 + 4 * 4 * 4];
        raw[..4].copy_from_slice(&map.to_le_bytes());
        raw[4..6].copy_from_slice(&4u16.to_le_bytes());
        raw[6..8].copy_from_slice(&4u16.to_le_bytes());
        raw[8..].fill(15);
        if wall {
            raw[8 + 4 * 8..8 + 5 * 8].fill(0);
        }
        Ground::new(Parts {
            map,
            size: [4, 4],
            grid: [3, 3],
            origin: Vec2::ZERO,
            extent: Vec2::splat(4.),
            surface: (0..9).map(|i| i as f32 * 2.).collect(),
            blocking: Blocking::from_bytes("测试", raw, map, 4, 4, false).unwrap(),
            models: Models::default(),
            gates: None,
            exact,
            suspended: false,
            terrain_floor: true,
        })
    }

    // 落点修正收到的应是整米格。
    fn adjust(cells: &[u8], size: [usize; 2], _: Vec2, _: Vec2) -> Option<Vec2> {
        assert_eq!((size, cells.len()), ([4, 4], 16), "落点修正应拿到整米格");
        Some(Vec2::new(0.25, 3.75))
    }

    #[test]
    fn suspended_maps_need_a_support_surface_to_stand() {
        let mut map = ground(7, false, None);
        let p = Vec2::new(0.25, 0.25);
        assert_eq!(map.stand(p), Some(map.elevation(p)));
        assert!(map.support(p).is_some());
        // 悬空地图没有模型支撑面：既不能站人，也没有支撑面可摆。
        map.suspended = true;
        assert_eq!(map.stand(p), None);
        assert!(map.support(p).is_none());
        // 不可通行处与悬空无关，同样为空。
        assert_eq!(ground(7, true, None).stand(Vec2::new(2.25, 0.25)), None);
    }

    #[test]
    fn rectangular_maps_index_each_axis_on_its_own() {
        // 4×6 米地图，高度表 3×4：x 向 3 个格点、z 向 4 个格点。
        let map: i32 = 9;
        let mut raw = vec![0u8; 8 + 4 * 4 * 6];
        raw[..4].copy_from_slice(&map.to_le_bytes());
        raw[4..6].copy_from_slice(&4u16.to_le_bytes());
        raw[6..8].copy_from_slice(&6u16.to_le_bytes());
        raw[8..].fill(15);
        let ground = Ground::new(Parts {
            map,
            size: [4, 6],
            grid: [3, 4],
            origin: Vec2::ZERO,
            extent: Vec2::new(4., 6.),
            surface: (0..12).map(|i| i as f32).collect(),
            blocking: Blocking::from_bytes("测试", raw, map, 4, 6, false).unwrap(),
            models: Models::default(),
            gates: None,
            exact: None,
            suspended: false,
            terrain_floor: true,
        });
        // 高度表索引为 x * grid[1] + y，格点 (1, 2) 是第 6 项。
        assert!((ground.terrain_height(Vec2::new(2., 4.)) - 6.).abs() < 1e-6);
        assert!(ground.valid(Vec2::new(0.25, 0.25)));
        assert!(ground.valid(Vec2::new(3.75, 5.75)), "长边末端仍可通行");
    }

    #[test]
    fn height_table_and_blocking_follow_the_parts() {
        let map = ground(7, true, None);
        // 对角切分插值：格点 (0,0)=0、(1,0)=6、(0,1)=2 的中点取两者均值。
        assert!((map.terrain_height(Vec2::new(1., 1.)) - 4.).abs() < 1e-6);
        // 没有模型支撑面时，站立高度就是地表高度。
        assert_eq!(map.elevation(Vec2::new(1., 1.)), map.terrain_height(Vec2::new(1., 1.)));
        assert!(map.valid(Vec2::new(0.25, 0.25)));
        assert!(!map.valid(Vec2::new(2.25, 0.25)), "墙格仍可站立");
        assert!(map.clear(Vec2::new(0.25, 0.25), Vec2::new(1.75, 1.75)));
        assert!(!map.clear(Vec2::new(0.25, 0.25), Vec2::new(3.75, 0.25)));
    }

    #[test]
    fn routes_are_cached_per_query_and_dropped_on_switch() {
        let mut map = ground(7, true, None);
        let (from, to) = (Vec2::new(0.25, 0.25), Vec2::new(3.75, 3.75));
        // 整列墙贯穿全图，没有绕行路线；查询仍进入缓存。
        assert!(map.approach_range(from, to, 0.5).is_empty());
        assert_eq!(map.cached_routes(), 1);
        assert!(map.approach_range(from, to, 0.5).is_empty());
        assert_eq!(map.cached_routes(), 1, "同一起终点与距离重复入缓存");
        map.switch_map(ground(8, false, None).blocking, 8);
        assert_eq!((map.map, map.cached_routes()), (8, 0));
        assert!(!map.approach_range(from, to, 0.5).is_empty(), "换图后仍沿用旧地图的阻挡");
    }

    #[test]
    fn unreachable_goal_is_adjusted_by_the_parts_search() {
        let (from, to) = (Vec2::new(0.25, 0.25), Vec2::new(3.75, 3.75));
        // 没有修正器时按不可达处理。
        assert!(ground(7, true, None).approach_range(from, to, 0.).is_empty());
        let path = ground(7, true, Some(adjust)).approach_range(from, to, 0.);
        assert_eq!(path.first(), Some(&Vec2::new(0.25, 3.75)), "路线终点应为修正后的可达落点");
    }

    #[test]
    fn trace_reports_blocking_only_after_two_seconds_without_leaving() {
        let mut trace = Trace::default();
        trace.reset(Vec2::ZERO, 0.);
        assert!(!trace.blocking(Vec2::ZERO, 1.));
        assert!(!trace.blocking(Vec2::new(1., 0.), 1.9));
        // 两秒内移动超过 √2 米不算卡住，但会从新位置重新计时。
        assert!(!trace.blocking(Vec2::new(5., 0.), 2.));
        assert!(!trace.blocking(Vec2::new(5., 0.), 3.9));
        // 原地不动满两秒判定为被挡，原点跟随当前位置。
        assert!(trace.blocking(Vec2::new(5., 0.), 4.));
        assert!(!trace.blocking(Vec2::new(5., 0.), 5.9));
        assert!(trace.blocking(Vec2::new(5.5, 0.), 6.));
    }

    #[test]
    fn trace_detour_is_reused_until_the_map_changes() {
        let (from, to) = (Vec2::new(0.25, 0.25), Vec2::new(3.75, 3.75));
        let mut trace = Trace::default();
        assert!(trace.detour(&ground(7, true, None), from, to, 0.).is_empty());
        // 地图编号参与缓存键，换图后必须重算。
        assert!(!trace.detour(&ground(8, false, None), from, to, 0.).is_empty());
    }
}
