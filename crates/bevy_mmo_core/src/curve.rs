// Unity 原始关键帧的时间、值、入切线与出切线。曲线两端保持端点值。
use serde::Deserialize;

#[derive(Clone, Deserialize)]
pub struct Key<const N: usize>(pub f32, [f32; N], [f32; N], [f32; N])
where
    [f32; N]: serde::de::DeserializeOwned;

pub fn sample<const N: usize>(keys: &[Key<N>], t: f32) -> [f32; N]
where
    [f32; N]: serde::de::DeserializeOwned,
{
    let i = keys.partition_point(|k| k.0 <= t);
    if i == 0 {
        return keys[0].1;
    }
    let a = &keys[i - 1];
    let Some(b) = keys.get(i) else { return a.1 };
    let dt = b.0 - a.0;
    let u = (t - a.0) / dt;
    let v = 1. - u;
    std::array::from_fn(|axis| (1. + 2. * u) * v * v * a.1[axis] + u * v * v * dt * a.3[axis] + (1. + 2. * v) * u * u * b.1[axis] - u * u * v * dt * b.2[axis])
}

/// 空轨道表示该通道沿用节点原值，非空轨道必须有序且位于动画时长内。
pub fn validate<const N: usize>(keys: &[Key<N>], duration: f32) -> Result<(), String>
where
    [f32; N]: serde::de::DeserializeOwned,
{
    let mut previous = -1.;
    for Key(t, value, incoming, outgoing) in keys {
        if !t.is_finite() || *t < 0. || *t <= previous || *t > duration || !value.iter().chain(incoming).chain(outgoing).all(|v| v.is_finite()) {
            return Err(format!("关键帧无效，时间 {t}，前一帧 {previous}，动画时长 {duration}"));
        }
        previous = *t;
    }
    Ok(())
}

/// 对象启用和发射率曲线使用 Unity 的无限切线表示阶梯，导出时写为 null。
#[derive(Deserialize, Clone)]
pub struct PropertyKey(f32, f32, Option<f32>, Option<f32>);

pub fn property(keys: &[PropertyKey], time: f32, initial: f32) -> f32 {
    let next = keys.partition_point(|key| key.0 <= time);
    let Some(a) = next.checked_sub(1).and_then(|i| keys.get(i)) else {
        return keys.first().map_or(initial, |key| key.1);
    };
    let Some(b) = keys.get(next) else { return a.1; };
    let (Some(outgoing), Some(incoming)) = (a.3, b.2) else { return a.1; };
    let dt = b.0 - a.0;
    let u = (time - a.0) / dt;
    let v = 1. - u;
    (1. + 2. * u) * v * v * a.1 + u * v * v * dt * outgoing
        + (1. + 2. * v) * u * u * b.1 - u * u * v * dt * incoming
}

pub fn validate_property(keys: &[PropertyKey]) -> Result<(), String> {
    let mut previous = -1.;
    for &PropertyKey(t, value, incoming, outgoing) in keys {
        if !t.is_finite() || t < 0. || t <= previous || !value.is_finite()
            || incoming.is_some_and(|v| !v.is_finite()) || outgoing.is_some_and(|v| !v.is_finite())
        {
            return Err(format!("特效属性关键帧无效，时间 {t}，前一帧 {previous}"));
        }
        previous = t;
    }
    Ok(())
}

/// 轨道使用自身的循环周期。没有周期时保留原时刻，由曲线控制两端。
#[inline]
pub fn phase(time: f32, period: Option<f32>) -> f32 {
    period.map_or(time, |duration| time.rem_euclid(duration))
}

/// 对可见性和发射开关使用同一取样阈值。没有曲线时沿用原始开关。
#[inline]
pub fn enabled(keys: &[PropertyKey], time: f32, initial: bool) -> bool {
    property(keys, time, if initial { 1. } else { 0. }) >= 0.5
}

#[test]
fn cyclic_switches_follow_their_own_clock() {
    assert_eq!(phase(-0.25, Some(1.)), 0.75);
    assert_eq!(phase(2., Some(1.)), 0.);
    assert_eq!(phase(2., None), 2.);
    assert!(enabled(&[], 1., true));
    assert!(!enabled(&[], 1., false));
    assert!(enabled(&[PropertyKey(0., 0.5, None, None)], 1., false));
}
