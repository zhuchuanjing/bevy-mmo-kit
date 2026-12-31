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

/// 跟随镜头在树冠和屋檐之间的可用臂长。仅修正当前帧的机位，不写回用户的轨道设置。
#[derive(Default, Clone)]
pub struct Framing {
    previous: Option<(Vec3, f32, usize)>,
}

impl Framing {
    /// 在原版探针和平滑之后检查最终视线。遇阻立即收臂，障碍移开后缓慢放回。
    pub fn place(
        &mut self,
        sight: &crate::scene::Sight,
        ground: &crate::ground::Ground,
        solids: &crate::camera_probe::Occluders,
        center: Vec3,
        eye: Vec3,
        dt: f32,
    ) -> (Vec3, Vec3) {
        self.try_place(sight, ground, solids, center, eye, dt).expect("镜头遮挡页未就绪")
    }

    /// 尚未拿到当前通道内的完整三角面时，不推进镜头平滑状态。
    pub fn try_place(
        &mut self,
        sight: &crate::scene::Sight,
        ground: &crate::ground::Ground,
        solids: &crate::camera_probe::Occluders,
        center: Vec3,
        eye: Vec3,
        dt: f32,
    ) -> Option<(Vec3, Vec3)> {
        let mut state = self.clone();
        let mut best = state.clear(sight, ground, solids, center, eye, dt)?;
        let mut focus = center;
        // 原地图的可行走路线偶尔紧贴草垛或檐口。胸口处四面受阻时，
        // 对头部和腰部重新求解，并检查调整后的视线，不允许镜头停在墙后。
        let required = eye.distance(center).min(2.8);
        if best.distance(center) + 0.001 < required {
            for h in [0.32, 0.54, 0.72, 0.9, -0.28, -0.48] {
                let aim = center + Vec3::Y * h;
                let proposed = eye + Vec3::Y * h;
                let end = ground.probe(solids, aim, proposed).unwrap_or(proposed);
                let mut trial = Self::default();
                let camera = trial.clear(sight, ground, solids, aim, end, dt)?;
                if (camera.distance(aim) > best.distance(focus) || sight.try_clearance(focus, best)? + 0.001 < best.distance(focus))
                    && sight.try_clearance(aim, camera)? + 0.001 >= camera.distance(aim)
                {
                    state = trial;
                    best = camera;
                    focus = aim;
                    if camera.distance(aim) >= required {
                        break;
                    }
                }
            }
        }
        *self = state;
        Some((best, focus))
    }

    fn clear(&mut self, sight: &crate::scene::Sight, ground: &crate::ground::Ground, solids: &crate::camera_probe::Occluders, center: Vec3, eye: Vec3, dt: f32) -> Option<Vec3> {
        let arm = eye - center;
        let distance = arm.length();
        if distance < 0.01 {
            self.previous = None;
            return Some(eye);
        }
        let prev = self.previous.filter(|(p, _, _)| p.distance_squared(center) < 4.);
        let yaw = arm.x.atan2(arm.z);
        let mut direction = arm / distance;
        let mut length = sight.try_clearance(center, eye)?;
        let mut selected = 0;
        // 仅在原方向将挤到人物身上时换角。先尝试上抬，再尝试左右。每个候选仍检测地形、墙和动态门。
        let minimum = distance.min(3.15);
        let last = prev.map_or(0, |v| v.2);
        if length + 0.001 < minimum || last != 0 && length < distance.min(3.85) {
            let choices = [(0., 0.68), (0., 1.02), (0.64, 0.43), (-0.64, 0.43), (1.35, 0.48), (-1.35, 0.48), (0., 1.38), (std::f32::consts::PI, 0.46)];
            let mut score = length;
            // 狭窄巷道中轴向候选可能全被墙挡住，再向周围试探斜向出口。
            let directions = choices.len() + 48;
            for i in std::iter::once(last).chain(1..=directions).filter(|&i| i != 0) {
                let (turn, pitch) = if i <= choices.len() {
                    choices[i - 1]
                } else {
                    if length >= minimum {
                        break;
                    }
                    let n = i - choices.len() - 1;
                    ((n % 16) as f32 * std::f32::consts::TAU / 16., [0.18, 0.79, 1.28][n / 16])
                };
                let alt = center + crate::camera::offset(yaw + turn, pitch, distance);
                let candidate = ground.probe(solids, center, alt).unwrap_or(alt);
                let free = sight.try_clearance(center, candidate)?.min(distance);
                let value = free + if i == last && free >= minimum { 0.55 } else { 0. };
                if value > score {
                    selected = i;
                    direction = (candidate - center).normalize_or_zero();
                    length = free;
                    score = value;
                    if length >= minimum {
                        break;
                    }
                }
            }
        }
        if let Some((_, old, _)) = prev {
            length = length.min(old + dt.clamp(0., 0.1) * 7.);
        }
        self.previous = Some((center, length, selected));
        Some(center + direction * length.max(distance.min(0.55)))
    }
}
