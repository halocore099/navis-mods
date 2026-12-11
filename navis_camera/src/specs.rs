//! Every setting this mod keeps, in one table: the registration, the readers and the panel all
//! use it, so a default or a range is written down once.

/// What a setting holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A number from `min` to `max` in steps of `step`.
    Range {
        min: f64,
        max: f64,
        step: f64,
        default: f64,
    },
    /// On or off.
    Toggle { default: bool },
}

/// One setting: its key (also its lang key's last part) and kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    pub key: &'static str,
    pub kind: Kind,
}

const fn range(key: &'static str, min: f64, max: f64, step: f64, default: f64) -> Spec {
    Spec {
        key,
        kind: Kind::Range {
            min,
            max,
            step,
            default,
        },
    }
}

const fn toggle(key: &'static str, default: bool) -> Spec {
    Spec {
        key,
        kind: Kind::Toggle { default },
    }
}

pub const ZOOM: &str = "zoom_level";
pub const ZOOM_SMOOTH: &str = "zoom_smooth";
pub const DISTANCE: &str = "third_person_distance";
pub const MAX_DISTANCE: &str = "max_distance";
pub const ALLOW_DETACH: &str = "allow_detach";
pub const CINEMATIC_SENSITIVITY: &str = "cinematic_sensitivity";
pub const SMOOTHING: &str = "smoothing";

/// Each custom perspective's settings, in `maths::Perspective` field order.
pub const PERSPECTIVE: [[&str; 5]; 2] = [
    ["p1_distance", "p1_height", "p1_side", "p1_yaw", "p1_pitch"],
    ["p2_distance", "p2_height", "p2_side", "p2_yaw", "p2_pitch"],
];

/// All settings, in the order the game's settings list shows them.
pub const SPECS: [Spec; 17] = [
    range(
        ZOOM,
        crate::maths::ZOOM_MIN,
        crate::maths::ZOOM_MAX,
        0.1,
        4.0,
    ),
    toggle(ZOOM_SMOOTH, true),
    range(DISTANCE, 1.0, 100.0, 0.5, 4.0),
    range(MAX_DISTANCE, 4.0, 100.0, 1.0, 8.0),
    toggle(ALLOW_DETACH, false),
    range(CINEMATIC_SENSITIVITY, 0.05, 1.0, 0.05, 0.3),
    range(SMOOTHING, 0.0, 0.95, 0.05, 0.0),
    // Over the right shoulder.
    range("p1_distance", 1.0, 100.0, 0.5, 3.0),
    range("p1_height", -2.0, 4.0, 0.25, 0.25),
    range("p1_side", -4.0, 4.0, 0.25, 1.0),
    range("p1_yaw", -180.0, 180.0, 15.0, 0.0),
    range("p1_pitch", -60.0, 60.0, 5.0, 0.0),
    // A portrait from the front.
    range("p2_distance", 1.0, 100.0, 0.5, 3.0),
    range("p2_height", -2.0, 4.0, 0.25, 0.0),
    range("p2_side", -4.0, 4.0, 0.25, 0.0),
    range("p2_yaw", -180.0, 180.0, 15.0, 180.0),
    range("p2_pitch", -60.0, 60.0, 5.0, 10.0),
];

/// The setting `key`.
pub fn spec(key: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.key == key)
}

/// The panel's tabs: their lang name and the settings each shows.
pub const TABS: [(&str, &[&str]); 5] = [
    ("zoom", &[ZOOM, ZOOM_SMOOTH]),
    ("distance", &[DISTANCE, MAX_DISTANCE, ALLOW_DETACH]),
    ("view_1", &PERSPECTIVE[0]),
    ("view_2", &PERSPECTIVE[1]),
    ("cinematic", &[CINEMATIC_SENSITIVITY, SMOOTHING]),
];

/// The tab that previews third-person distance, and the first perspective tab.
pub const TAB_ZOOM: usize = 0;
pub const TAB_DISTANCE: usize = 1;
pub const TAB_VIEW: usize = 2;

/// Digits after the point that `step` needs: 0.05 has 2, 0.5 has 1, 15 has 0.
pub fn decimals(step: f64) -> usize {
    (0..4)
        .find(|&d| {
            let scaled = step * 10f64.powi(d as i32);
            (scaled - scaled.round()).abs() < 1e-9
        })
        .unwrap_or(4)
}

/// `value` written as the settings keep it: on its step, with the step's digits.
pub fn format(value: f64, step: f64) -> String {
    let value = crate::maths::snap(value, step);
    format!("{value:.*}", decimals(step))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_names_known_settings_once() {
        let mut seen = Vec::new();
        for (_, keys) in TABS {
            for key in keys {
                assert!(spec(key).is_some(), "{key}");
                assert!(!seen.contains(key), "{key} twice");
                seen.push(key);
            }
        }
        assert_eq!(seen.len(), SPECS.len());
    }

    #[test]
    fn defaults_sit_inside_their_ranges() {
        for s in SPECS {
            if let Kind::Range {
                min, max, default, ..
            } = s.kind
            {
                assert!(min <= default && default <= max, "{}", s.key);
            }
        }
    }

    #[test]
    fn numbers_are_written_on_their_step() {
        assert_eq!(decimals(0.05), 2);
        assert_eq!(decimals(0.5), 1);
        assert_eq!(decimals(15.0), 0);
        assert_eq!(format(8.29, 0.1), "8.3");
        assert_eq!(format(-0.26, 0.25), "-0.25");
        assert_eq!(format(172.0, 15.0), "165");
    }
}
