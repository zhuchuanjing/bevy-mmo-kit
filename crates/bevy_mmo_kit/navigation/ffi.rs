// 与 bevy_mmo_terrain 的 grid.rs 一起编译，无需为游戏服链接渲染库。
macro_rules! export_navigation {
    ($movement:ident, $ray:ident) => {
        // 托管调用期间 byte[] 固定在原地，不持有跨调用指针。距离为零仅做整段校验。
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $movement(
            data: *const u8,
            len: i32,
            map: i32,
            width: i32,
            height: i32,
            mesh: i32,
            x: f32,
            z: f32,
            tx: f32,
            tz: f32,
            distance: f32,
            ox: *mut f32,
            oz: *mut f32,
        ) -> i32 {
            if data.is_null() || len < 8 || ox.is_null() || oz.is_null() || !distance.is_finite() || distance < 0. {
                return 0;
            }
            let raw = unsafe { std::slice::from_raw_parts(data, len as usize) };
            let Some(grid) = Grid::read(raw, map, width as usize, height as usize, mesh != 0) else {
                return 0;
            };
            let a = [x, z];
            let b = [tx, tz];
            if distance == 0. {
                return grid.clear(a, b) as i32;
            }
            let [nx, nz] = if grid.clear(a, b) {
                b
            } else {
                let Some(&next) = grid.route(a, b, 0.).last() else { return 0 };
                next
            };
            let length = (nx - x).hypot(nz - z);
            if length <= 0. {
                return 0;
            }
            let step = if distance >= length { [nx, nz] } else { [x + (nx - x) * (distance / length), z + (nz - z) * (distance / length)] };
            if !grid.clear(a, step) {
                return 0;
            }
            unsafe {
                *ox = step[0];
                *oz = step[1];
            }
            1
        }

        // 与 Navigation.NpcRayResult 同序。只返回能从起点直达的结果，失败时不移动。
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $ray(
            data: *const u8, len: i32, map: i32, width: i32, height: i32,
            x: f32, z: f32, tx: f32, tz: f32, ox: *mut f32, oz: *mut f32,
        ) -> i32 {
            if ox.is_null() || oz.is_null() {
                return 0;
            }
            unsafe { *ox = x; *oz = z; }
            if data.is_null() || len < 8 {
                return 0;
            }
            let raw = unsafe { std::slice::from_raw_parts(data, len as usize) };
            let Some(grid) = Grid::read(raw, map, width as usize, height as usize, true) else { return 0 };
            let Some((point, clipped)) = grid.npc_ray([x, z], [tx, tz]) else { return 0 };
            if !grid.clear([x, z], point) {
                return 3;
            }
            unsafe { *ox = point[0]; *oz = point[1]; }
            if clipped { 2 } else { 1 }
        }
    };
}
