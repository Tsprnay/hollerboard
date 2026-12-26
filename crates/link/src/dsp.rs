/// Catmull-Rom interpolation between `b` and `c`, with `t` in `0.0..1.0`.
pub fn interpolate(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * t + c2) * t + c1) * t + b
}

/// Leaves normal levels untouched and rounds off peaks instead of cutting them.
pub fn soft_clip(sample: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let level = sample.abs();
    if level <= KNEE {
        return sample;
    }
    let excess = (level - KNEE) / (1.0 - KNEE);
    (KNEE + (1.0 - KNEE) * excess.tanh()).copysign(sample)
}

#[cfg(test)]
mod tests {
    use super::soft_clip;

    #[test]
    fn never_exceeds_full_scale() {
        assert_eq!(soft_clip(0.5), 0.5);
        assert!(soft_clip(10.0) <= 1.0);
        assert!(soft_clip(-10.0) >= -1.0);
        assert!(soft_clip(0.9) > soft_clip(0.85));
    }
}
