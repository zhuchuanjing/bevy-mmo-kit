//! 巡游路径与挂点采样。坐标、动作、速度和途经的场景由宿主决定。
use crate::skin::Bone;
use bevy::prelude::*;

/// 沿宿主给出的原始任务目标，逐段调用同一地图的玩家寻路。节点按行进顺序返回。
/// 任一目标不可达时返回其序号，不拼接跨越障碍的直线。
pub fn itinerary(ground: &crate::ground::Ground, mut from: Vec2, stops: &[Vec2], range: f32) -> Result<Vec<Vec2>, usize> {
    let mut path = Vec::new();
    for (i, &goal) in stops.iter().enumerate() {
        if from.distance(goal) <= range {
            continue;
        }
        for point in ground.approach_range(from, goal, range).into_iter().rev() {
            if point != from {
                path.push(point);
                from = point;
            }
        }
        if !from.is_finite() || !goal.is_finite() || from.distance(goal) > range + 0.001 {
            return Err(i);
        }
    }
    Ok(path)
}

/// 逐帧从骨骼局部变换求坐骑鞍点、头顶或其他挂点在模型内的坐标。
pub fn joint_position(joint: usize, bones: &[Bone], sample: impl Fn(usize) -> Transform) -> Vec3 {
    let mut point = Vec3::ZERO;
    let mut parent = Some(joint);
    while let Some(i) = parent {
        point = sample(i).transform_point(point);
        parent = bones[i].parent;
    }
    point
}

/// 沿任务路径跟拍时，后方空间不足便提高机位，再检查两侧。每个候选都走同一碰撞探针。
pub fn tour_eye(ground: &crate::ground::Ground, solids: &crate::camera_probe::Occluders, center: Vec3, eye: Vec3) -> Option<Vec3> {
    let mut best = ground.probe(solids, center, eye)?;
    if best.distance_squared(center) >= 9. {
        return Some(best);
    }
    let offset = eye - center;
    let yaw = offset.x.atan2(offset.z);
    for (turn, pitch) in [(0., 0.7), (0., 1.08), (0.8, 0.5), (-0.8, 0.5), (1.57, 0.5), (-1.57, 0.5), (std::f32::consts::PI, 0.4), (0., 1.44)] {
        let target = center + crate::camera::offset(yaw + turn, pitch, offset.length());
        let candidate = ground.probe(solids, center, target).unwrap_or(target);
        if candidate.distance_squared(center) > best.distance_squared(center) {
            best = candidate;
        }
        if best.distance_squared(center) >= 12.25 {
            break;
        }
    }
    Some(best)
}

/// 游览中的移动镜头。随行方向为基准，依次侧跟、从正面回望、仰拍、拉远和环绕。
/// 注视点始终绑定角色。仰拍镜头降低机位，同时保留人物和远处天际线。
pub fn travelling(base: crate::camera::Orbit, height: f32, seconds: f32) -> (crate::camera::Orbit, f32) {
    let t = seconds.rem_euclid(48.);
    let keys: [(f32, f32, f32, f32, f32); 13] = [
        (0., 0., base.pitch, 1., 0.),
        (4., 0., base.pitch, 1., 0.),
        (8., 1.25, 0.14, 0.84, -0.18),
        (12., 1.46, 0.16, 0.8, -0.18),
        (16., 2.91, 0.12, 0.82, -0.1),
        (20., 3.28, 0.09, 0.94, -0.1),
        (25., 5.95, -0.115, 0.77, 0.42),
        (28., 6.27, -0.12, 0.8, 0.54),
        (32., 6.95, 0.52, 1.62, 0.12),
        (35., 7.21, 0.57, 1.7, 0.12),
        (39., 8.23, 0.22, 1.03, 0.),
        (43., 10.96, 0.16, 0.87, -0.12),
        (48., std::f32::consts::TAU * 2., base.pitch, 1., 0.),
    ];
    let i = keys.partition_point(|k| k.0 <= t).clamp(1, keys.len() - 1);
    let (a, y, p, r, h) = keys[i - 1];
    let (b, y1, p1, r1, h1) = keys[i];
    let u = (t - a) / (b - a);
    let s = u * u * (3. - 2. * u);
    (crate::camera::Orbit { yaw: base.yaw + y.lerp(y1, s), pitch: p.lerp(p1, s), distance: base.distance * r.lerp(r1, s) }, height + h.lerp(h1, s))
}
