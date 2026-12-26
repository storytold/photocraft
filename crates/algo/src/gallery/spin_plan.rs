//! All possible sample counts share a bounded rotation table per pin.
use crate::SpinPin;

pub(super) struct Plan {
    rotations: Vec<(f32, f32)>,
}
impl Plan {
    #[cfg(test)]
    pub(super) fn rotation(&self, count: usize, sample: usize) -> Option<(f32, f32)> {
        self.rotations(count)?.get(sample).copied()
    }
    pub(super) fn rotations(&self, count: usize) -> Option<&[(f32, f32)]> {
        if !(2..=64).contains(&count) {
            return None;
        }
        let start = count.checked_mul(count - 1)?.checked_div(2)?.checked_sub(1)?;
        self.rotations.get(start..start.checked_add(count)?)
    }
}
/// The angle of sample `j` of `count`, each in the middle of its part of an arc of `theta`.
pub(super) fn angle(theta: f32, count: usize, j: usize) -> f32 {
    theta * ((j as f32 + 0.5) / count as f32 - 0.5)
}
pub(super) fn prepare(pins: &[SpinPin]) -> Option<Vec<Plan>> {
    // Under 2 MiB, even for 120 overlapping pins. Larger lists keep direct sampling.
    if pins.len() > 120 {
        return None;
    }
    let mut plans = Vec::new();
    plans.try_reserve_exact(pins.len()).ok()?;
    for p in pins {
        let theta = p.blur_angle.clamp(0.0, 360.0).to_radians();
        let mut rotations = Vec::new();
        rotations.try_reserve_exact(2079).ok()?;
        for count in 2..=64 {
            for j in 0..count {
                rotations.push(angle(theta, count, j).sin_cos());
            }
        }
        plans.push(Plan { rotations });
    }
    Some(plans)
}
