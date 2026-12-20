// 使用相同地形包的 grid.rs 执行独立回归。
mod grid;
use grid::Grid;
include!("ffi.rs");
export_navigation!(move_step, clip_npc_ray);

#[cfg(test)]
mod tests {
    use super::*;
    fn trace(raw: &[u8], a: [f32; 2], b: [f32; 2]) -> (i32, [f32; 2]) {
        let (mut x, mut z) = (-1., -1.);
        let code = unsafe {
            clip_npc_ray(raw.as_ptr(), raw.len() as i32, 7, 4, 3, a[0], a[1], b[0], b[1], &mut x, &mut z)
        };
        if code == 1 || code == 2 {
            assert!(Grid::read(raw, 7, 4, 3, true).unwrap().clear(a, [x, z]));
        }
        (code, [x, z])
    }

    fn plane() -> Vec<u8> {
        let mut raw = vec![7, 0, 0, 0, 4, 0, 3, 0];
        raw.extend([255; 48]);
        raw
    }

    #[test]
    fn npc_preserves_subcell_and_clips_at_map_limits() {
        let d = plane();
        let a = [0.12, 0.45];
        for b in [a, [0.31, 0.01], [3.975, 2.999], [0., 0.]] {
            assert_eq!(trace(&d, a, b), (1, b));
        }
        assert_eq!(trace(&d, a, [-100., 3.]), (1, [0., 2.5]));
        assert_eq!(trace(&d, a, [4., -0.1]), (1, [3.5, 0.]));
    }

    #[test]
    fn npc_stops_at_last_cell_without_turning() {
        let mut d = plane();
        d[8 + 3 * 6 + 1] = 0;
        let (a, b) = ([0.33, 0.78], [3.88, 0.84]);
        assert_eq!(trace(&d, a, b), (2, [1., 0.5]));
        assert_eq!(trace(&d, b, a), (2, [2., 0.5]));
        assert_eq!(trace(&d, a, [1.7, 0.8]), (2, [1., 0.5]));
        assert!(!Grid::read(&d, 7, 4, 3, true).unwrap().route(a, b, 0.).is_empty());
    }

    #[test]
    fn npc_checks_directed_portals_and_both_corner_orderings() {
        let (a, b) = ([0.2, 0.2], [0.7, 0.7]);
        for (cell, bit) in [(0,16), (0,64), (1,16), (6,64)] {
            let mut d = plane();
            d[8+cell] &= !bit;
            assert_eq!(trace(&d, a, b), (2, [0., 0.]));
            assert_eq!(trace(&d, b, a), (1, a));
        }
    }

    #[test]
    fn npc_rejects_invalid_inputs_and_blocked_start() {
        let mut d = plane();
        let a = [0.2, 0.3];
        assert_eq!(trace(&d[..7], a, a), (0, a));
        assert_eq!(trace(&d, a, [f32::NAN, 0.]), (0, a));
        assert_eq!(trace(&d, a, [0., f32::INFINITY]), (0, a));
        assert_eq!(trace(&d, [-0.1, 0.2], a), (0, [-0.1, 0.2]));
        d[8] = 0;
        assert_eq!(trace(&d, a, [3., 1.]), (0, a));
    }

    #[test]
    fn monster_walks_around_wall_without_exceeding_tick_budget() {
        let mut raw = vec![1, 0, 0, 0, 6, 0, 4, 0];
        raw.extend([255; 96]);
        for z in 0..7 {
            raw[8 + 5 * 8 + z] = 0;
        }
        let grid = Grid::read(&raw, 1, 6, 4, true).unwrap();
        let target = [4.25, 0.25];
        let mut p = [0.25, 0.25];
        assert!(!grid.clear(p, target));
        for _ in 0..150 {
            let mut x = 0.;
            let mut z = 0.;
            let ok = unsafe { move_step(raw.as_ptr(), raw.len() as i32, 1, 6, 4, 1, p[0], p[1], target[0], target[1], 0.13, &mut x, &mut z) };
            assert_eq!(ok, 1, "追击停在 {p:?}");
            assert!((p[0] - x).hypot(p[1] - z) <= 0.13001);
            assert!(grid.clear(p, [x, z]));
            p = [x, z];
            if p == target {
                return;
            }
        }
        panic!("追击未到达，停在 {p:?}");
    }
}
