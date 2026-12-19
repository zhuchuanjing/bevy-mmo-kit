//! Unity AudioSource 的距离增益。曲线横轴为距离相对 MaxDistance 的比例。
pub fn distance_gain(distance: f32, near: f32, far: f32, linear: bool, curve: &[[f32; 4]]) -> f32 {
    if let Some(first) = curve.first() {
        let t = (distance / far).clamp(0., 1.);
        if t <= first[0] {
            return first[1];
        }
        for pair in curve.windows(2) {
            let [x0, y0, _, out_slope] = pair[0];
            let [x1, y1, in_slope, _] = pair[1];
            if t <= x1 {
                // Hermite 切线按原时间轴给出，换到当前区间时乘以区间长度。
                let width = x1 - x0;
                let u = (t - x0) / width;
                let v = 1. - u;
                return ((1. + 2. * u) * v * v * y0 + (1. + 2. * v) * u * u * y1 + width * u * v * (v * out_slope - u * in_slope)).clamp(0., 1.);
            }
        }
        return curve[curve.len() - 1][1];
    }
    if distance <= near {
        1.
    } else if distance >= far {
        0.
    } else if linear {
        (far - distance) / (far - near)
    } else {
        near / distance
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_gain_at_zero_near_distance() {
        let keys = [[0., 1., 0., -1.], [1., 0., -1., 0.]];
        for d in 0..=50 {
            let gain = distance_gain(d as f32, 0., 50., false, &keys);
            assert!((gain - (50 - d) as f32 / 50.).abs() < 1e-6);
        }
    }

    #[test]
    fn short_segment_scales_tangents_and_holds_endpoints() {
        let keys = [[0.1, 1., 0., -1.], [0.6, 0.2, 0., 0.]];
        assert_eq!(distance_gain(0., 0., 20., false, &keys), 1.);
        assert!((distance_gain(7., 0., 20., false, &keys) - 0.5375).abs() < 1e-6);
        assert_eq!(distance_gain(24., 0., 20., false, &keys), 0.2);
    }

    #[test]
    fn linear_and_logarithmic() {
        assert_eq!(distance_gain(1., 2., 10., true, &[]), 1.);
        assert_eq!(distance_gain(6., 2., 10., true, &[]), 0.5);
        assert_eq!(distance_gain(4., 2., 10., false, &[]), 0.5);
        assert_eq!(distance_gain(10., 2., 10., true, &[]), 0.);
    }
}
