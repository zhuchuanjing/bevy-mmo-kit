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
