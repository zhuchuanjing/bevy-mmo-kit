//! 寻路的坐标转换、数据解包、节点序列封装与 C 接口。实际搜索由调用方给出的 C 函数执行，
//! 引擎不链接任何游戏自己的寻路实现。
use bevy::prelude::*;

/// 搜索函数的 C 接口：在行宽 `width` 的方格上从 `(x0,y0)` 寻路到 `(x1,y1)`，
/// 节点按从起点到终点的顺序写入 `out`，`count` 是 `out` 的容量。
/// 返回节点数；不可达时返回不大于零的值；节点数超过容量时只返回数量、不写数据。
pub type Search = unsafe extern "C" fn(grid: *const u8, width: i32, x0: i32, y0: i32, x1: i32, y1: i32, out: *mut u32, count: i32) -> i32;

// wasm32-unknown-unknown 没有 C 运行库。头部保存 Rust 释放时需要的分配大小。
#[cfg(target_arch = "wasm32")]
mod memory {
    use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
    #[unsafe(no_mangle)]
    extern "C" fn route_allocate(bytes: usize) -> *mut u8 {
        let size = bytes.checked_add(16).unwrap();
        let layout = Layout::from_size_align(size, 16).unwrap();
        unsafe {
            let p = alloc(layout);
            if p.is_null() {
                handle_alloc_error(layout);
            }
            p.cast::<usize>().write(size);
            p.add(16)
        }
    }
    #[unsafe(no_mangle)]
    unsafe extern "C" fn route_release(p: *mut u8) {
        if !p.is_null() {
            unsafe {
                let base = p.sub(16);
                let size = base.cast::<usize>().read();
                dealloc(base, Layout::from_size_align(size, 16).unwrap());
            }
        }
    }
}

/// 世界坐标取整到半米格。
pub fn grid(p: Vec2) -> IVec2 {
    IVec2::new((p.x - 0.5).round_ties_even() as i32, (p.y - 0.5).round_ties_even() as i32)
}

/// 按原版位序把每字节解成四个格值。
pub fn decode(bytes: &[u8]) -> Vec<u8> {
    // XYBitWriter 按字节从高位写入，每一对位内部先写低位。
    bytes.iter().flat_map(|b| [6, 4, 2, 0].map(|shift| [0, 2, 1, 3][((b >> shift) & 3) as usize])).collect()
}

/// 用 `search` 搜索从 `from` 到 `to` 的路径，返回从终点到起点的节点序列。不可达时为空。
pub fn route_with(search: Search, cells: &[u8], width: usize, from: Vec2, to: Vec2) -> Vec<Vec2> {
    assert_eq!(cells.len(), width * width);
    let a = grid(from);
    let b = grid(to);
    let mut path = Vec::<u32>::with_capacity(width * 2);
    loop {
        // 搜索实现按行宽复制格子，仅在容量足够时写出节点。
        let len = unsafe { search(cells.as_ptr(), width as i32, a.x, a.y, b.x, b.y, path.as_mut_ptr(), path.capacity() as i32) };
        if len <= 0 {
            return Vec::new();
        }
        if len as usize > path.capacity() {
            path.reserve_exact(len as usize);
            continue;
        }
        unsafe {
            path.set_len(len as usize);
        }
        return path.into_iter().rev().map(|id| Vec2::new((id & 0xffff) as f32 + 0.5, (id >> 16) as f32 + 0.5)).collect();
    }
}

/// 沿路线推进的结果。
pub enum Advance {
    /// 指向下一个节点的偏移，`stride` 已截断到节点距离。
    Step { offset: Vec2, stride: f32 },
    /// 末端节点已抵达，但调用方暂不允许弹出（例如服务端尚未确认）。
    Wait,
    /// 路线已空。
    Empty,
}

/// 弹出末端已抵达节点，取下一个节点并截断步长。
/// `reached` 判断末端节点是否算抵达：`Some(true)` 弹出、`Some(false)` 停在节点、`None` 已抵达但暂不能弹出。
pub fn advance(path: &mut Vec<Vec2>, position: Vec2, stride: f32, mut reached: impl FnMut(Vec2) -> Option<bool>) -> Advance {
    while let Some(&next) = path.last() {
        match reached(next) {
            Some(true) => {
                path.pop();
            }
            Some(false) => {
                let offset = next - position;
                return Advance::Step { offset, stride: stride.min(offset.length()) };
            }
            None => return Advance::Wait,
        }
    }
    Advance::Empty
}

// 整格方向会提前弹出墙角节点。按真实拐点移动，最后一步由调用者截到节点。
pub fn direction(path: &mut Vec<Vec2>, position: Vec2) -> Option<Vec2> {
    let reached = |next: Vec2| Some(!((next - position).length_squared() > 0.04 * 0.04));
    match advance(path, position, 0., reached) {
        Advance::Step { offset, .. } => Some(offset.normalize()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 沿对角线走到终点的假搜索：起点或终点不可通行时返回负值，容量不足时只返回节点数。
    unsafe extern "C" fn diagonal(grid: *const u8, width: i32, x0: i32, y0: i32, x1: i32, y1: i32, out: *mut u32, count: i32) -> i32 {
        let cells = unsafe { std::slice::from_raw_parts(grid, (width * width) as usize) };
        if cells[(y0 * width + x0) as usize] == 3 || cells[(y1 * width + x1) as usize] == 3 {
            return -1;
        }
        let mut nodes = Vec::new();
        let (mut x, mut y) = (x0, y0);
        loop {
            nodes.push((x as u32) | ((y as u32) << 16));
            if (x, y) == (x1, y1) {
                break;
            }
            x += (x1 - x).signum();
            y += (y1 - y).signum();
        }
        if nodes.len() as i32 <= count {
            for (i, node) in nodes.iter().enumerate() {
                unsafe { out.add(i).write(*node) };
            }
        }
        nodes.len() as i32
    }

    #[test]
    fn original_bit_order_and_grid_rounding() {
        assert_eq!(decode(&[0b00_10_01_11]), [0, 1, 2, 3]);
        assert_eq!(grid(Vec2::new(529., 77.)), IVec2::new(528, 76));
    }

    #[test]
    fn route_reverses_nodes_and_reports_unreachable() {
        let mut cells = vec![1; 100];
        let a = Vec2::splat(2.5);
        let b = Vec2::splat(7.5);
        // 起点格不可通行时搜索返回负值，按不可达处理。
        cells[22] = 3;
        assert!(route_with(diagonal, &cells, 10, a, b).is_empty());
        cells[22] = 1;
        // 搜索按起点到终点写出节点，封装后翻成从终点到起点。
        let path = route_with(diagonal, &cells, 10, a, b);
        assert_eq!(path.first(), Some(&b));
        assert_eq!(path.last(), Some(&a));
        assert_eq!(path.len(), 6);
    }

    // 固定返回四十个节点的假搜索，用来覆盖容量不足时的重试。
    unsafe extern "C" fn forty(_grid: *const u8, _width: i32, x0: i32, y0: i32, x1: i32, y1: i32, out: *mut u32, count: i32) -> i32 {
        let node = |x: i32, y: i32| (x as u32 & 0xffff) | ((y as u32) << 16);
        let mut nodes = vec![node(x0, y0)];
        nodes.extend((1..39).map(|i| node(x0 + i, y0)));
        nodes.push(node(x1, y1));
        if nodes.len() as i32 <= count {
            for (i, node) in nodes.iter().enumerate() {
                unsafe { out.add(i).write(*node) };
            }
        }
        nodes.len() as i32
    }

    #[test]
    fn route_grows_the_buffer_when_the_search_needs_more_room() {
        let cells = vec![1; 100];
        let a = Vec2::splat(2.5);
        let b = Vec2::splat(7.5);
        // 初始容量是行宽的两倍，四十个节点需要重新申请后重试。
        let path = route_with(forty, &cells, 10, a, b);
        assert_eq!(path.len(), 40);
        assert_eq!(path.first(), Some(&b));
        assert_eq!(path.last(), Some(&a));
    }

    #[test]
    fn direction_pops_reached_nodes_and_stops_at_the_end() {
        let mut path = vec![Vec2::new(3., 0.), Vec2::new(2., 0.), Vec2::new(1., 0.)];
        // 末尾是最近的下一个节点。
        assert_eq!(direction(&mut path, Vec2::new(0., 0.)), Some(Vec3::X.truncate()));
        // 走进 0.04 米内的节点被弹出，下一步指向更远的拐点。
        assert_eq!(direction(&mut path, Vec2::new(1.02, 0.)), Some(Vec3::X.truncate()));
        assert_eq!(path, [Vec2::new(3., 0.), Vec2::new(2., 0.)]);
        assert_eq!(direction(&mut path, Vec2::new(2.02, 0.)), Some(Vec3::X.truncate()));
        // 走完全部节点后没有方向可给。
        assert_eq!(direction(&mut path, Vec2::new(3.02, 0.)), None);
        assert!(path.is_empty());
    }

    #[test]
    fn advance_pops_only_confirmed_equal_nodes_and_clips_stride() {
        let mut path = vec![Vec2::new(3., 0.), Vec2::new(2., 0.), Vec2::new(1., 0.)];
        let here = Vec2::new(1., 0.);
        let reached = move |confirmed: bool| move |next: Vec2| if next != here { Some(false) } else if confirmed { Some(true) } else { None };
        // 末端节点与位置相等但尚未确认：保留节点，本帧不推进。
        assert!(matches!(advance(&mut path, here, 2., reached(false)), Advance::Wait));
        assert_eq!(path.len(), 3);
        // 已确认后弹出末端节点，步长截到下一个节点的距离。
        match advance(&mut path, here, 2., reached(true)) {
            Advance::Step { offset, stride } => {
                assert_eq!(offset, Vec2::new(1., 0.));
                assert_eq!(stride, 1.);
            }
            _ => panic!("应推进到下一个节点"),
        }
        assert_eq!(path, [Vec2::new(3., 0.), Vec2::new(2., 0.)]);
        // 下一个节点未抵达时不弹出，步长取 speed*dt 与节点距离中较小者。
        match advance(&mut path, here, 0.25, reached(true)) {
            Advance::Step { offset, stride } => {
                assert_eq!(offset, Vec2::new(1., 0.));
                assert_eq!(stride, 0.25);
            }
            _ => panic!("应返回指向末端节点的偏移"),
        }
        assert_eq!(path, [Vec2::new(3., 0.), Vec2::new(2., 0.)]);
    }

    #[test]
    fn advance_reports_empty_route_after_popping_all_nodes() {
        let mut path = vec![Vec2::new(1., 0.)];
        let here = Vec2::new(1., 0.);
        let reached = |next: Vec2| Some(next == here);
        assert!(matches!(advance(&mut path, here, 1., reached), Advance::Empty));
        assert!(path.is_empty());
    }
}
