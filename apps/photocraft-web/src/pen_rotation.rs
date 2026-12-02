//! Pointer Events cannot distinguish unsupported twist from an initial measured zero.
//! A nonzero reading establishes the same active pointer; callers clear it on termination.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RotationTracker {
    pointer: Option<i32>,
    observed: bool,
}
impl RotationTracker {
    pub(crate) fn observe(&mut self, pointer: i32, rotation: i32) -> Option<bool> {
        if self.pointer != Some(pointer) {
            self.pointer = Some(pointer);
            self.observed = false;
        }
        // The documented range is 0..359; an invalid value is not a valid axis reading.
        if !(0..360).contains(&rotation) {
            return Some(false);
        }
        self.observed |= rotation != 0;
        self.observed.then_some(true)
    }
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero_is_unknown_until_the_active_pointer_reports_valid_rotation() {
        let mut tracker = RotationTracker::default();
        assert_eq!(tracker.observe(1, 0), None);
        assert_eq!(tracker.observe(1, 90), Some(true));
        assert_eq!(tracker.observe(1, 0), Some(true));
        assert_eq!(tracker.observe(2, 0), None);
        assert_eq!(tracker.observe(1, 0), None);
        assert_eq!(tracker.observe(1, 180), Some(true));
        tracker.clear();
        assert_eq!(tracker.observe(1, 0), None, "pointer IDs can be reused after a contact ends");
    }
    #[test]
    fn invalid_twist_never_establishes_a_rotation_axis() {
        let mut tracker = RotationTracker::default();
        assert_eq!(tracker.observe(1, i32::MAX), Some(false));
        assert_eq!(tracker.observe(1, -1), Some(false));
        assert_eq!(tracker.observe(1, 0), None);
    }
}
