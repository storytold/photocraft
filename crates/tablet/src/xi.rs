//! XInput2 tablet valuators → [`Sample`]s. Pure (no X calls), so it is tested on every platform;
//! `x11.rs` queries the devices and feeds raw events here.
//!
//! A tablet tool is a slave pointer device with an "Abs Pressure" valuator (the xf86-input-wacom
//! and xf86-input-libinput drivers and Xwayland all label their axes with the standard
//! `AXIS_LABEL_PROP_*` atom names). Each valuator is normalised from its advertised `min..max`:
//!
//! - pressure → 0..1;
//! - tilt: drivers report degrees (libinput, Xwayland: -64..63; wacom: -64..63 units of about a
//!   degree), used as-is when the range fits in ±90, otherwise scaled to ±[`TILT_DEGREES`];
//! - "Abs Rotary Z" (Art Pen barrel rotation) → 0..360.
//!
//! The eraser is a separate device whose name says so ("… Pen eraser", "… Eraser (0x…)"), as
//! GTK and Krita detect it. Raw events only carry the valuators that changed, so the last value
//! of each axis is kept per device.

use std::collections::HashMap;

use crate::{Sample, Update};

/// Tilt for valuators that don't report degrees: the extremes of the range.
pub const TILT_DEGREES: f64 = 60.0;

/// Valuator numbers beyond this are ignored (the protocol allows 65535; real devices have < 16).
pub const MAX_AXES: usize = 64;

/// Devices kept (hostile servers could report thousands).
pub const MAX_DEVICES: usize = 256;

/// Which pen axis a valuator carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AxisKind {
    Pressure,
    TiltX,
    TiltY,
    Rotation,
}

impl AxisKind {
    /// From a valuator's label atom name.
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "Abs Pressure" => Some(AxisKind::Pressure),
            "Abs Tilt X" => Some(AxisKind::TiltX),
            "Abs Tilt Y" => Some(AxisKind::TiltY),
            "Abs Rotary Z" => Some(AxisKind::Rotation),
            _ => None,
        }
    }
}

/// One valuator of a device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub kind: AxisKind,
    /// Valuator number (index into a raw event's valuator mask).
    pub number: u16,
    pub min: f64,
    pub max: f64,
}

impl Axis {
    /// Map a raw value of this axis to the sample's units.
    fn map(&self, v: f64) -> f32 {
        if !v.is_finite() {
            return match self.kind {
                AxisKind::Pressure => 1.0,
                _ => 0.0,
            };
        }
        let span = self.max - self.min;
        let unit = if span.is_finite() && span > 0.0 { ((v - self.min) / span).clamp(0.0, 1.0) } else { v.clamp(0.0, 1.0) };
        match self.kind {
            AxisKind::Pressure => unit as f32,
            AxisKind::TiltX | AxisKind::TiltY => {
                if self.min >= -90.0 && self.max <= 90.0 && span > 0.0 {
                    v.clamp(-90.0, 90.0) as f32
                } else {
                    ((unit * 2.0 - 1.0) * TILT_DEGREES) as f32
                }
            }
            AxisKind::Rotation => (unit * 360.0) as f32,
        }
    }
}

/// A slave pointer device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: u16,
    /// `XIQueryDevice` name (for diagnostics).
    pub name: String,
    /// The eraser end of a pen.
    pub eraser: bool,
    /// Pen axes (other valuators are not kept).
    pub axes: Vec<Axis>,
}

impl Device {
    /// Build from what `XIQueryDevice` reports: the name and each valuator's (number, label,
    /// min, max).
    pub fn new(id: u16, name: &str, valuators: impl IntoIterator<Item = (u16, String, f64, f64)>) -> Self {
        let axes = valuators
            .into_iter()
            .filter(|(n, ..)| usize::from(*n) < MAX_AXES)
            .filter_map(|(number, label, min, max)| Some(Axis { kind: AxisKind::from_label(&label)?, number, min, max }))
            .take(MAX_AXES)
            .collect();
        Self { id, name: name.to_string(), eraser: name.to_ascii_lowercase().contains("eraser"), axes }
    }

    /// A pen (tip or eraser): has a pressure axis.
    pub fn is_tablet(&self) -> bool {
        self.axes.iter().any(|a| a.kind == AxisKind::Pressure)
    }
}

/// Escape a device name before capping the single-line XInput inventory diagnostic.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn diagnostic_name(name: &str) -> String {
    const MAX_NAME_CHARS: usize = 128;
    let mut chars = name.chars().flat_map(char::escape_debug);
    let mut name: String = chars.by_ref().take(MAX_NAME_CHARS).collect();
    if chars.next().is_some() {
        let _ = name.pop();
        name.push('…');
    }
    name
}

/// The values a raw event carries: valuator numbers set in `mask` (32 per word, LSB first)
/// paired, in order, with `values`. Extra mask bits beyond the values are ignored.
pub fn valuators<'a>(mask: &'a [u32], values: &'a [f64]) -> impl Iterator<Item = (u16, f64)> + 'a {
    let numbers = mask
        .iter()
        .enumerate()
        .flat_map(|(w, bits)| (0..32u32).filter(move |b| bits & (1 << b) != 0).map(move |b| w.saturating_mul(32).saturating_add(b as usize)));
    numbers.zip(values.iter().copied()).filter_map(|(n, v)| u16::try_from(n).ok().map(|n| (n, v)))
}

/// Devices and the last value of each pen axis.
#[derive(Clone, Debug, Default)]
pub struct State {
    devices: HashMap<u16, Device>,
    last: HashMap<u16, [Option<f32>; 4]>,
}

impl State {
    /// Replace the device list (after `XIQueryDevice`, on start and hierarchy changes).
    pub fn set_devices(&mut self, devices: impl IntoIterator<Item = Device>) {
        let devices: HashMap<_, _> = devices.into_iter().take(MAX_DEVICES).map(|d| (d.id, d)).collect();
        // Cached values are already mapped: changed ranges or axes make them stale.
        // XIQueryDevice may return the same classes in a different order.
        self.last.retain(|id, _| match (self.devices.get(id), devices.get(id)) {
            (Some(old), Some(new)) => old.eraser == new.eraser && old.axes.len() == new.axes.len() && old.axes.iter().all(|axis| new.axes.contains(axis)),
            _ => false,
        });
        self.devices = devices;
    }

    pub fn device(&self, id: u16) -> Option<&Device> {
        self.devices.get(&id)
    }

    /// A raw motion / button event from slave device `id` with its changed valuators.
    /// Tablet devices give a sample; other known pointers mean a mouse; unknown ids (masters,
    /// devices added since the last query) change nothing.
    pub fn handle(&mut self, id: u16, valuators: impl IntoIterator<Item = (u16, f64)>) -> Update {
        let Some(dev) = self.devices.get(&id) else { return Update::Keep };
        if !dev.is_tablet() {
            return Update::Set(None);
        }
        let last = self.last.entry(id).or_default();
        for (n, v) in valuators {
            for a in dev.axes.iter().filter(|a| a.number == n) {
                let slot = match a.kind {
                    AxisKind::Pressure => 0,
                    AxisKind::TiltX => 1,
                    AxisKind::TiltY => 2,
                    AxisKind::Rotation => 3,
                };
                if let Some(s) = last.get_mut(slot) {
                    *s = if a.kind == AxisKind::Rotation && !v.is_finite() { None } else { Some(a.map(v)) };
                }
            }
        }
        let [pressure, tilt_x, tilt_y, rotation] = *last;
        Update::Set(Some(
            Sample {
                rotation_available: Some(rotation.is_some()),
                pressure: pressure.unwrap_or(0.0),
                tilt_x: tilt_x.unwrap_or(0.0),
                tilt_y: tilt_y.unwrap_or(0.0),
                rotation: rotation.unwrap_or(0.0),
                eraser: dev.eraser,
            }
            .sanitized(),
        ))
    }
}

/// A 32.32 fixed-point X value as f64.
pub fn fp3232(integral: i32, frac: u32) -> f64 {
    f64::from(integral) + f64::from(frac) / 4_294_967_296.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_name_escapes_control_characters() {
        let raw = "Pen eraser\nInjected\r\t\u{1b}[31m";
        let device = wacom(9, raw);
        let formatted = diagnostic_name(&device.name);
        assert_eq!(formatted, r"Pen eraser\nInjected\r\t\u{1b}[31m");
        assert!(!formatted.chars().any(char::is_control));
        assert_eq!(device.name, raw);
        assert!(device.eraser);
    }

    #[test]
    fn diagnostic_name_preserves_plain_unicode_empty_and_truncation() {
        for name in ["", "Wacom 绘图笔 Café🙂"] {
            assert_eq!(diagnostic_name(name), name);
        }
        assert_eq!(diagnostic_name(&"笔".repeat(128)), "笔".repeat(128));
        assert_eq!(diagnostic_name(&"笔".repeat(129)), format!("{}…", "笔".repeat(127)));
    }

    #[test]
    fn diagnostic_name_caps_the_escaped_output() {
        assert_eq!(diagnostic_name(&"\t".repeat(64)), r"\t".repeat(64));
        let formatted = diagnostic_name(&"\t".repeat(65));
        assert_eq!(formatted.chars().count(), 128);
        assert!(formatted.ends_with('…'));
        assert!(!formatted.chars().any(char::is_control));
    }

    fn wacom(id: u16, name: &str) -> Device {
        Device::new(
            id,
            name,
            [
                (0, "Abs X".to_string(), 0.0, 44704.0),
                (1, "Abs Y".to_string(), 0.0, 27940.0),
                (2, "Abs Pressure".to_string(), 0.0, 65535.0),
                (3, "Abs Tilt X".to_string(), -64.0, 63.0),
                (4, "Abs Tilt Y".to_string(), -64.0, 63.0),
                (5, "Abs Rotary Z".to_string(), -900.0, 899.0),
            ],
        )
    }

    fn mouse(id: u16) -> Device {
        Device::new(id, "Logitech USB Optical Mouse", [(0, "Rel X".to_string(), -1.0, -1.0), (1, "Rel Y".to_string(), -1.0, -1.0)])
    }

    fn sample(u: Update) -> Sample {
        match u {
            Update::Set(Some(s)) => s,
            other => panic!("expected a sample, got {other:?}"),
        }
    }

    #[test]
    fn mask_pairs_numbers_with_values() {
        let v: Vec<_> = valuators(&[0b10_0101, 1], &[1.0, 2.0, 3.0, 4.0]).collect();
        assert_eq!(v, vec![(0, 1.0), (2, 2.0), (5, 3.0), (32, 4.0)]);
        // Fewer values than mask bits (malformed): stop at the values.
        assert_eq!(valuators(&[u32::MAX; 4], &[7.0]).count(), 1);
        assert_eq!(valuators(&[], &[7.0]).count(), 0);
    }

    #[test]
    fn devices_and_eraser_detection() {
        assert!(wacom(9, "Wacom Intuos Pro M Pen stylus").is_tablet());
        assert!(!wacom(9, "Wacom Intuos Pro M Pen stylus").eraser);
        assert!(wacom(10, "Wacom Intuos Pro M Pen eraser").eraser);
        assert!(wacom(11, "HUION Kamvas Pen Eraser (0x1)").eraser);
        assert!(!mouse(12).is_tablet());
        let pad = Device::new(13, "Wacom Intuos Pro M Pad pad", [(5, "Abs Wheel".to_string(), 0.0, 71.0)]);
        assert!(!pad.is_tablet() && pad.axes.is_empty());
    }

    #[test]
    fn valuators_normalise_to_pressure_degrees_and_rotation() {
        let mut st = State::default();
        st.set_devices([wacom(9, "Pen stylus"), wacom(10, "Pen eraser"), mouse(12)]);
        let s = sample(st.handle(9, [(0, 100.0), (2, 32767.5), (3, -30.0), (4, 45.0), (5, 0.0)]));
        assert_eq!(s.pressure, 0.5);
        assert_eq!((s.tilt_x, s.tilt_y), (-30.0, 45.0));
        assert!((s.rotation - 180.0).abs() < 0.2, "{}", s.rotation);
        assert!(!s.eraser);
        // Raw events only carry changed axes: the others keep their last value.
        let s = sample(st.handle(9, [(2, 65535.0)]));
        assert_eq!((s.pressure, s.tilt_x, s.tilt_y), (1.0, -30.0, 45.0));
        // The eraser device has its own state and flag.
        let s = sample(st.handle(10, [(2, 0.0)]));
        assert!(s.eraser && s.pressure == 0.0 && s.tilt_x == 0.0);
        // A mouse moving means mouse; a master or unknown id changes nothing.
        assert_eq!(st.handle(12, [(0, 3.0)]), Update::Set(None));
        assert_eq!(st.handle(2, [(2, 3.0)]), Update::Keep);
    }

    /// #10460's pressure values use the device's advertised range, including sparse updates.
    /// XIAllDevices can deliver master and slave copies; this is a protocol control sequence,
    /// not a claim that the reporter supplied a complete ordered application event trace.
    #[test]
    fn intuos_pressure_survives_master_copies_sparse_motion_and_release() {
        for master_first in [false, true] {
            let mut st = State::default();
            st.set_devices([Device::new(19, "Wacom Intuos3 6x11 Pen stylus", [(2, "Abs Pressure".into(), 0.0, 65536.0)]), mouse(12)]);
            for raw in [53107.0, 50289.0, 17296.0, 0.0] {
                if master_first {
                    assert_eq!(st.handle(2, [(2, raw)]), Update::Keep);
                }
                let pen = sample(st.handle(19, valuators(&[1 << 2], &[raw])));
                assert!((f64::from(pen.pressure) - raw / 65536.0).abs() < 1e-6);
                if !master_first {
                    assert_eq!(st.handle(2, [(2, raw)]), Update::Keep);
                }
                assert_eq!(sample(st.handle(19, [(0, 10.0), (1, 20.0)])).pressure, pen.pressure);
                assert_eq!(st.handle(99, [(2, raw)]), Update::Keep, "an unknown device cannot replace a pen");
                // A query refresh (DeviceChanged) preserves the same device's unchanged axes.
                st.set_devices([Device::new(19, "Wacom Intuos3 6x11 Pen stylus", [(2, "Abs Pressure".into(), 0.0, 65536.0)]), mouse(12)]);
                assert_eq!(sample(st.handle(19, [])).pressure, pen.pressure);
            }
            assert_eq!(sample(st.handle(19, [])).pressure, 0.0, "release without changed axes retains lift pressure");
            assert_eq!(st.handle(12, [(0, 1.0)]), Update::Set(None), "a genuine mouse clears pen state");
            st.set_devices([mouse(12)]);
            assert_eq!(st.handle(19, [(2, 53107.0)]), Update::Keep, "removed devices do not revive pressure");
        }
    }

    #[test]
    fn refreshing_devices_resets_changed_mappings_only() {
        let original = wacom(9, "Pen stylus");
        let unchanged = wacom(10, "Pen eraser");
        let removed = wacom(11, "Pen stylus");
        let mut st = State::default();
        st.set_devices([original.clone(), unchanged.clone(), removed.clone()]);
        let _ = st.handle(9, [(2, 32767.5), (3, -30.0), (4, 45.0)]);
        let cached = sample(st.handle(10, [(2, 49151.25), (3, 12.0), (5, 0.0)]));
        let _ = st.handle(11, [(2, 65535.0)]);

        let mut changed = original;
        changed.axes.retain(|a| a.kind != AxisKind::TiltY);
        changed.axes.iter_mut().find(|a| a.kind == AxisKind::Pressure).unwrap().max *= 2.0;
        // XIQueryDevice does not promise a stable class order.
        let mut reordered = unchanged.clone();
        reordered.axes.reverse();
        st.set_devices([changed.clone(), reordered]);

        let fresh = sample(st.handle(9, []));
        assert_eq!((fresh.pressure, fresh.tilt_x, fresh.tilt_y, fresh.rotation), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(sample(st.handle(9, [(2, 32767.5)])).pressure, 0.25);
        assert_eq!(sample(st.handle(10, [])), cached, "unchanged mappings retain their sample");
        assert_eq!(st.handle(11, []), Update::Keep);

        st.set_devices([changed, unchanged, removed]);
        assert_eq!(sample(st.handle(11, [])).pressure, 0.0, "removed devices lose their cached sample");
    }

    #[test]
    fn tilt_ranges_that_are_not_degrees_are_scaled() {
        let d =
            Device::new(1, "pen", [(2, "Abs Pressure".into(), 0.0, 1023.0), (3, "Abs Tilt X".into(), 0.0, 127.0), (4, "Abs Tilt Y".into(), -1000.0, 1000.0)]);
        let mut st = State::default();
        st.set_devices([d]);
        let s = sample(st.handle(1, [(3, 127.0), (4, -1000.0)]));
        assert_eq!((s.tilt_x, s.tilt_y), (60.0, -60.0));
    }

    #[test]
    fn hostile_device_data_does_not_panic() {
        let mut st = State::default();
        // Empty, inverted, zero-width and non-finite ranges; huge valuator numbers.
        let d = Device::new(
            1,
            "",
            [
                (2, "Abs Pressure".into(), 5.0, 5.0),
                (3, "Abs Tilt X".into(), 90.0, -90.0),
                (4, "Abs Tilt Y".into(), f64::NEG_INFINITY, f64::INFINITY),
                (5, "Abs Rotary Z".into(), f64::NAN, f64::NAN),
                (u16::MAX, "Abs Pressure".into(), 0.0, 1.0),
            ],
        );
        assert_eq!(d.axes.len(), 4, "out-of-range valuator numbers are dropped");
        st.set_devices([d]);
        for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN, -0.0, 1e300] {
            let s = sample(st.handle(1, [(2, v), (3, v), (4, v), (5, v)]));
            assert!((0.0..=1.0).contains(&s.pressure), "{v}: {s:?}");
            assert!((-90.0..=90.0).contains(&s.tilt_x) && (-90.0..=90.0).contains(&s.tilt_y), "{v}: {s:?}");
            assert!((0.0..360.0).contains(&s.rotation), "{v}: {s:?}");
        }
        // Lots of devices are capped.
        st.set_devices((0..2000u16).map(|i| Device::new(i, "x", [])));
        assert!(st.devices.len() <= MAX_DEVICES);
        // Valuator values with no matching device axis are ignored.
        st.set_devices([wacom(3, "pen")]);
        let s = sample(st.handle(3, valuators(&[u32::MAX; 2048], &[0.5; 4096]).collect::<Vec<_>>()));
        assert!(s.pressure < 0.001);
    }

    #[test]
    fn fixed_point() {
        assert_eq!(fp3232(3, 1 << 31), 3.5);
        assert_eq!(fp3232(-2, 0), -2.0);
    }
}

#[cfg(test)]
mod rotation_availability_tests {
    use super::*;
    fn sample(update: Update) -> Sample {
        let Update::Set(Some(sample)) = update else { panic!("pen") };
        sample
    }
    #[test]
    fn rotation_requires_a_reported_axis_and_keeps_a_valid_zero_between_packets() {
        let pressure = (2, "Abs Pressure".into(), 0.0, 1.0);
        let mut st = State::default();
        st.set_devices([Device::new(1, "Pen", [pressure.clone()])]);
        assert_eq!(sample(st.handle(1, [(2, 0.5)])).rotation_available, Some(false));
        st.set_devices([Device::new(1, "Pen", [pressure.clone(), (3, "Abs Rotary Z".into(), 0.0, 360.0)])]);
        assert_eq!(sample(st.handle(1, [(3, 0.0)])).rotation_available, Some(true));
        let unchanged = sample(st.handle(1, [(2, 0.8)]));
        assert_eq!((unchanged.rotation, unchanged.rotation_available), (0.0, Some(true)));
        assert_eq!(sample(st.handle(1, [(3, f64::NAN)])).rotation_available, Some(false));
        st.set_devices([Device::new(1, "Pen", [pressure])]);
        assert_eq!(sample(st.handle(1, [])).rotation_available, Some(false));
    }
}
