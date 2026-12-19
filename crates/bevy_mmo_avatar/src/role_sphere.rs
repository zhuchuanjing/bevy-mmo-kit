//! 角色点选。球心沿射线移动，返回首次接触有向盒时球心走过的世界距离。
use bevy::{math::DVec3, prelude::*};

/// 与角色点选的 SphereCast 一致，起点已经重叠的盒不参与拾取。
/// 变换包含局部盒的偏移和旋转，可含非均匀缩放和镜像。剪切体不是有向盒。
pub fn sweep_box(ray: Ray3d, radius: f32, max_distance: f32, transform: &GlobalTransform, half_extents: Vec3) -> Option<f32> {
    if !radius.is_finite() || radius < 0. || !max_distance.is_finite() || max_distance <= 0. || !half_extents.is_finite() || half_extents.min_element() <= 0. {
        return None;
    }
    let world = transform.affine();
    let offset = ray.origin.as_dvec3() - Vec3::from(world.translation).as_dvec3();
    let direction = ray.direction.as_vec3().as_dvec3().try_normalize()?;
    let m = world.matrix3;
    let mut axes = [DVec3::ZERO; 3];
    let mut half = half_extents.as_dvec3();
    for (i, column) in [m.x_axis, m.y_axis, m.z_axis].into_iter().enumerate() {
        let v = Vec3::from(column).as_dvec3();
        axes[i] = v.try_normalize()?;
        half[i] *= v.length();
        if axes[..i].iter().any(|a| a.dot(axes[i]).abs() > 1e-5) {
            return None;
        }
    }
    let project = |v: DVec3| DVec3::from_array(axes.map(|axis| axis.dot(v)));
    let origin = project(offset);
    let velocity = project(direction);
    let radius_sq = f64::from(radius).powi(2);
    if !origin.is_finite() || (origin.abs() - half).max(DVec3::ZERO).length_squared() <= radius_sq {
        return None;
    }

    // 按射线穿过六个面所在平面的时刻分段。每段中球心最近的特征固定
    // （面、棱或顶点），到它的距离平方是二次函数。按时间求第一个根。
    let end = f64::from(max_distance);
    let mut cuts = [0.; 8];
    cuts[1] = end;
    let mut n = 2;
    for i in 0..3 {
        if velocity[i] == 0. {
            continue;
        }
        for face in [-half[i], half[i]] {
            let t = (face - origin[i]) / velocity[i];
            if t > 0. && t < end {
                cuts[n] = t;
                n += 1;
            }
        }
    }
    cuts[..n].sort_unstable_by(f64::total_cmp);
    for bounds in cuts[..n].windows(2) {
        let (start, stop) = (bounds[0], bounds[1]);
        if start == stop {
            continue;
        }
        let mid = origin + velocity * ((start + stop) * 0.5);
        let outside = mid.abs().cmpgt(half);
        let delta = DVec3::select(outside, origin + velocity * start - mid.clamp(-half, half), DVec3::ZERO);
        if delta.length_squared() <= radius_sq {
            return Some(start as f32);
        }
        let v = DVec3::select(outside, velocity, DVec3::ZERO);
        let speed_sq = v.length_squared();
        if speed_sq == 0. {
            continue;
        }
        let closest = -delta.dot(v) / speed_sq;
        if closest < 0. {
            continue;
        }
        let remaining = radius_sq - (delta + v * closest).length_squared();
        if remaining < 0. {
            continue;
        }
        let entry = start + (closest - (remaining / speed_sq).sqrt()).max(0.);
        if entry <= stop {
            return Some(entry as f32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cast(x: f32, y: f32, range: f32) -> Option<f32> {
        sweep_box(Ray3d::new(vec3(x, y, 5.), Dir3::NEG_Z), 0.5, range, &GlobalTransform::IDENTITY, Vec3::splat(0.5))
    }
    #[test]
    fn face_edges_corners_and_cutoff() {
        assert_eq!(cast(0., 0., 4.), Some(4.));
        assert_eq!(cast(0., 0., 3.9999), None);
        assert_eq!(cast(0.95, 0.95, 200.), None);
        assert_eq!(cast(1., 0., 200.), Some(4.5));
        assert_eq!(cast(1.0001, 0., 200.), None);
        assert!((cast(0.8, 0., 200.).unwrap() - 4.1).abs() < 1e-5);
        assert!((cast(0.8, 0.8, 200.).unwrap() - (4.5 - 0.07_f32.sqrt())).abs() < 1e-5);
        assert_eq!(cast(0.8, 0.8, 4.2), None);
    }

    #[test]
    fn mirrored_rotated_and_scaled_box() {
        let rot = Quat::from_rotation_y(1.1) * Quat::from_rotation_x(-0.39);
        let center = vec3(92., 3., 231.);
        let world = GlobalTransform::from(Transform { translation: center, rotation: rot, scale: vec3(2., 1., -3.) });
        let ray = Ray3d::new(center + rot * vec3(1.3, 0., 6.), Dir3::new(rot * Vec3::NEG_Z).unwrap());
        let t = sweep_box(ray, 0.5, 200., &world, Vec3::splat(0.5)).unwrap();
        assert!((t - 4.1).abs() < 0.00003, "{t}");
        assert_eq!(sweep_box(ray, 0.5, 4., &world, Vec3::splat(0.5)), None);
    }

    #[test]
    fn oblique_ray_enters_a_different_region_before_contact() {
        let origin = vec3(2.5, 0., 4.);
        let ray = Ray3d::new(origin, Dir3::new(vec3(-1., 0., -2.)).unwrap());
        let hit = sweep_box(ray, 0.5, 200., &GlobalTransform::IDENTITY, Vec3::splat(0.5)).unwrap();
        let p = ray.get_point(hit);
        assert!(((p - p.clamp(Vec3::splat(-0.5), Vec3::splat(0.5))).length() - 0.5).abs() < 1e-5);
        assert!(p.x > 0.5 && p.z > 0.5);
        let ray = Ray3d::new(vec3(2., 0., 5.), Dir3::new(vec3(-1., 0., -2.)).unwrap());
        assert!((sweep_box(ray, 0.5, 200., &GlobalTransform::IDENTITY, Vec3::splat(0.5)).unwrap() - 20_f32.sqrt()).abs() < 1e-5);
    }
    #[test]
    fn overlapping_behind_and_invalid_are_excluded() {
        let half = Vec3::splat(0.5);
        for (origin, dir) in [(Vec3::ZERO, Dir3::Z), (Vec3::Z * 0.9, Dir3::NEG_Z), (Vec3::Z * 3., Dir3::Z)] {
            assert_eq!(sweep_box(Ray3d::new(origin, dir), 0.5, 200., &GlobalTransform::IDENTITY, half), None);
        }
        let ray = Ray3d::new(Vec3::Z * 3., Dir3::NEG_Z);
        assert_eq!(sweep_box(ray, 0.5, 200., &GlobalTransform::from_scale(Vec3::ZERO), half), None);
        assert_eq!(sweep_box(ray, f32::NAN, 200., &GlobalTransform::IDENTITY, half), None);
    }
}
