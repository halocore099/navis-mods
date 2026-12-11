//! Pure camera maths, kept apart so it can be unit-tested. Angles follow the game: yaw in degrees
//! with 0 looking south (+Z) and 90 looking west (-X), pitch in degrees with +90 looking down.

/// The least and most zoom, as a multiple of the normal view.
pub const ZOOM_MIN: f64 = 1.5;
pub const ZOOM_MAX: f64 = 50.0;
/// One scroll step multiplies or divides the zoom by this.
pub const ZOOM_STEP: f64 = 1.2;
/// The closest a third-person or custom camera comes, in blocks.
pub const DISTANCE_MIN: f64 = 1.0;

/// `zoom` moved `steps` scroll steps (positive zooms in), kept within the zoom range.
pub fn zoom_after_scroll(zoom: f64, steps: i32) -> f64 {
    (zoom * ZOOM_STEP.powi(steps)).clamp(ZOOM_MIN, ZOOM_MAX)
}

/// `distance` moved `steps` scroll steps (positive comes closer): a block a step up close, a
/// tenth of the distance a step further out, kept within `DISTANCE_MIN..=max`.
pub fn distance_after_scroll(distance: f64, steps: i32, max: f64) -> f64 {
    let step = (distance * 0.1).max(1.0);
    let raw = distance - f64::from(steps) * step;
    // Land on whole blocks up close so repeated steps stay tidy.
    let raw = if raw < 10.0 { raw.round() } else { raw };
    raw.clamp(DISTANCE_MIN, max.max(DISTANCE_MIN))
}

/// The mouse sensitivity option (0..1) that turns the view `1 / factor` as far as `sensitivity`
/// does. The game turns by `(0.6 s + 0.2)^3`, so the cube root of the factor comes off that
/// base; the option can't go below 0, which is the slowest the game turns.
pub fn sensitivity_for(sensitivity: f64, factor: f64) -> f64 {
    if factor <= 1.0 {
        return sensitivity;
    }
    let base = 0.6 * sensitivity + 0.2;
    ((base / factor.cbrt() - 0.2) / 0.6).max(0.0)
}

/// How far to move toward a target this frame, `dt` seconds long, so that `retention` of the
/// gap is left after each 60th of a second: 0 jumps straight there, near 1 eases slowly.
pub fn ease_alpha(retention: f64, dt: f64) -> f64 {
    let retention = retention.clamp(0.0, 0.99);
    if retention == 0.0 {
        return 1.0;
    }
    1.0 - retention.powf((dt * 60.0).max(0.0))
}

/// `from` moved `alpha` of the way to `to`.
pub fn lerp3(from: [f64; 3], to: [f64; 3], alpha: f64) -> [f64; 3] {
    [
        from[0] + (to[0] - from[0]) * alpha,
        from[1] + (to[1] - from[1]) * alpha,
        from[2] + (to[2] - from[2]) * alpha,
    ]
}

/// The unit vector a camera with this yaw and pitch looks along.
pub fn forward(yaw: f32, pitch: f32) -> [f64; 3] {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

/// The unit vector to the screen's right for a camera with this yaw, level with the ground.
pub fn right(yaw: f32) -> [f64; 3] {
    let yaw = f64::from(yaw).to_radians();
    [-yaw.cos(), 0.0, -yaw.sin()]
}

/// One custom perspective: where the camera sits around the player's eyes and where it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Perspective {
    /// Blocks back along the camera's view.
    pub distance: f64,
    /// Blocks up from the eyes.
    pub height: f64,
    /// Blocks to the right of the player (negative: left).
    pub side: f64,
    /// Degrees added to the player's yaw (180 faces the player).
    pub yaw: f32,
    /// Degrees added to the player's pitch.
    pub pitch: f32,
}

impl Perspective {
    /// The camera's yaw and pitch for a player looking along `yaw` and `pitch`.
    pub fn angles(&self, yaw: f32, pitch: f32) -> (f32, f32) {
        (yaw + self.yaw, (pitch + self.pitch).clamp(-90.0, 90.0))
    }

    /// Where the camera wants to be for a player whose eyes are at `eye`, looking along `yaw`
    /// and `pitch`: up and aside from the eyes, then `distance` back along its own view.
    pub fn target(&self, eye: [f64; 3], yaw: f32, pitch: f32) -> [f64; 3] {
        let (cam_yaw, cam_pitch) = self.angles(yaw, pitch);
        let back = forward(cam_yaw, cam_pitch);
        let side = right(yaw);
        [
            eye[0] + side[0] * self.side - back[0] * self.distance,
            eye[1] + self.height - back[1] * self.distance,
            eye[2] + side[2] * self.side - back[2] * self.distance,
        ]
    }
}

/// `to` pulled back toward `from` by `margin` blocks, never past `from`: where a camera can sit
/// when something blocks the way at `to`.
pub fn pull_back(from: [f64; 3], to: [f64; 3], margin: f64) -> [f64; 3] {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if len <= margin {
        return from;
    }
    lerp3(from, to, (len - margin) / len)
}

/// Points from `from` to `to`, `step` apart, `to` last (`from` itself left out).
pub fn march(from: [f64; 3], to: [f64; 3], step: f64) -> impl Iterator<Item = [f64; 3]> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = (len / step.max(1e-3)).ceil().max(1.0) as usize;
    (1..=n).map(move |i| lerp3(from, to, i as f64 / n as f64))
}

/// Whether `point` (block-local) is inside collision box `b` (`[x0, y0, z0, x1, y1, z1]`) grown
/// by `margin` on every side.
pub fn inside(b: &[f64; 6], point: [f64; 3], margin: f64) -> bool {
    (0..3).all(|axis| point[axis] > b[axis] - margin && point[axis] < b[axis + 3] + margin)
}

/// `value` on the nearest multiple of `step`, as the settings' sliders keep it.
pub fn snap(value: f64, step: f64) -> f64 {
    (value / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
    }

    #[test]
    fn zoom_scrolls_within_its_range() {
        assert!((zoom_after_scroll(4.0, 1) - 4.8).abs() < 1e-9);
        assert!((zoom_after_scroll(4.8, -1) - 4.0).abs() < 1e-9);
        assert_eq!(zoom_after_scroll(1.6, -5), ZOOM_MIN);
        assert_eq!(zoom_after_scroll(40.0, 5), ZOOM_MAX);
    }

    #[test]
    fn distance_steps_a_block_up_close_and_a_tenth_far_out() {
        assert_eq!(distance_after_scroll(4.0, -1, 8.0), 5.0);
        assert_eq!(distance_after_scroll(4.0, 1, 8.0), 3.0);
        assert_eq!(distance_after_scroll(8.0, -1, 8.0), 8.0);
        assert_eq!(distance_after_scroll(1.0, 3, 8.0), DISTANCE_MIN);
        assert!((distance_after_scroll(50.0, -1, 100.0) - 55.0).abs() < 1e-9);
    }

    #[test]
    fn zoomed_turning_slows_by_the_zoom() {
        let turn = |s: f64| (0.6 * s + 0.2_f64).powi(3);
        let s = sensitivity_for(0.5, 8.0);
        assert!((turn(s) - turn(0.5) / 8.0).abs() < 1e-9);
        assert_eq!(sensitivity_for(0.5, 1.0), 0.5);
        assert_eq!(sensitivity_for(0.0, 50.0), 0.0);
    }

    #[test]
    fn easing_follows_the_frame_time() {
        assert_eq!(ease_alpha(0.0, 0.016), 1.0);
        assert!((ease_alpha(0.5, 1.0 / 60.0) - 0.5).abs() < 1e-9);
        // Two half-length frames move as far as one full one.
        let half = ease_alpha(0.5, 1.0 / 120.0);
        assert!((1.0 - (1.0 - half) * (1.0 - half) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn view_vectors_follow_the_games_angles() {
        assert!(close(forward(0.0, 0.0), [0.0, 0.0, 1.0]));
        assert!(close(forward(90.0, 0.0), [-1.0, 0.0, 0.0]));
        assert!(close(forward(0.0, 90.0), [0.0, -1.0, 0.0]));
        assert!(close(right(0.0), [-1.0, 0.0, 0.0]));
        assert!(close(right(90.0), [0.0, 0.0, -1.0]));
    }

    #[test]
    fn a_perspective_sits_behind_and_beside() {
        let p = Perspective {
            distance: 4.0,
            height: 1.0,
            side: 2.0,
            yaw: 0.0,
            pitch: 0.0,
        };
        // Looking south (+Z): 4 back is -Z, right is -X.
        assert!(close(
            p.target([0.0, 64.0, 0.0], 0.0, 0.0),
            [-2.0, 65.0, -4.0]
        ));
        let front = Perspective {
            yaw: 180.0,
            side: 0.0,
            height: 0.0,
            ..p
        };
        assert!(close(
            front.target([0.0, 64.0, 0.0], 0.0, 0.0),
            [0.0, 64.0, 4.0]
        ));
        assert_eq!(p.angles(10.0, 80.0), (10.0, 80.0));
        let tilted = Perspective { pitch: 30.0, ..p };
        assert_eq!(tilted.angles(10.0, 80.0), (10.0, 90.0));
    }

    #[test]
    fn saved_values_land_on_slider_steps() {
        assert!((snap(8.29, 0.1) - 8.3).abs() < 1e-9);
        assert!((snap(55.2, 0.5) - 55.0).abs() < 1e-9);
    }

    #[test]
    fn marching_ends_on_the_target() {
        let points: Vec<_> = march([0.0; 3], [1.0, 0.0, 0.0], 0.25).collect();
        assert_eq!(points.len(), 4);
        assert!(close(points[0], [0.25, 0.0, 0.0]));
        assert!(close(points[3], [1.0, 0.0, 0.0]));
        assert!(inside(
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            [0.5, 0.5, 0.5],
            0.0
        ));
        assert!(inside(
            &[0.0, 0.0, 0.0, 1.0, 0.5, 1.0],
            [0.5, 0.6, 0.5],
            0.25
        ));
        assert!(!inside(
            &[0.0, 0.0, 0.0, 1.0, 0.5, 1.0],
            [0.5, 0.9, 0.5],
            0.25
        ));
    }

    #[test]
    fn pulling_back_stops_short_of_the_wall() {
        assert!(close(
            pull_back([0.0; 3], [10.0, 0.0, 0.0], 0.5),
            [9.5, 0.0, 0.0]
        ));
        assert!(close(pull_back([0.0; 3], [0.2, 0.0, 0.0], 0.5), [0.0; 3]));
    }
}
