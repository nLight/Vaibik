//! CSS-style transitions for the faceplate.
//!
//! gpui swaps `hover` / `active` styles in a single frame; the web UI eases the same
//! changes over 60–150 ms (`transition: … .12s ease`). Views report hover and press here,
//! read eased values back while rendering, and keep requesting frames while any value
//! is still moving.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::{rgba, BoxShadow, Hsla, Rgba, SharedString};

// The web UI's durations (desktop/ui/styles.css).
pub const PRESS_MS: u64 = 60; // transform .06s
pub const PTT_PRESS_MS: u64 = 70; // .ptt-round transform .07s
pub const FADE_MS: u64 = 120; // box-shadow / color / background / filter .12s
pub const LED_MS: u64 = 150; // .led background / box-shadow .15s

#[derive(Clone, Copy)]
struct Tween {
    from: [f32; 4],
    to: [f32; 4],
    start: Instant,
    duration: Duration,
}

impl Tween {
    fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        (now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32()).min(1.0)
    }

    fn sample(&self, now: Instant) -> [f32; 4] {
        let t = css_ease(self.progress(now));
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * t)
    }
}

pub struct Motion {
    tweens: HashMap<SharedString, Tween>,
    hovered: HashSet<SharedString>,
    pressed: Option<SharedString>,
    // Keys and controls rendered this frame. Anything else left the screen: its hover or
    // press can no longer be released by an event, and it should reappear at rest.
    touched: HashSet<SharedString>,
    seen: HashSet<SharedString>,
    now: Instant,
    reduce: bool,
}

impl Motion {
    pub fn new() -> Self {
        Self {
            tweens: HashMap::new(),
            hovered: HashSet::new(),
            pressed: None,
            touched: HashSet::new(),
            seen: HashSet::new(),
            now: Instant::now(),
            reduce: false,
        }
    }

    /// Call once per render; all values in the frame are sampled at this instant.
    /// `reduce` mirrors the system "Reduce motion" setting (`prefers-reduced-motion`).
    pub fn begin_frame(&mut self, reduce: bool) {
        self.now = Instant::now();
        self.reduce = reduce;
        self.touched.clear();
        self.seen.clear();
    }

    /// Forgets controls and values that were not rendered this frame. Returns whether
    /// anything is still easing, i.e. whether the view needs another frame.
    pub fn end_frame(&mut self) -> bool {
        let seen = &self.seen;
        self.hovered.retain(|id| seen.contains(id));
        if self.pressed.as_ref().is_some_and(|id| !seen.contains(id)) {
            self.pressed = None;
        }
        let touched = &self.touched;
        self.tweens.retain(|key, _| touched.contains(key));
        self.animating()
    }

    /// Marks a hover/press-tracked control as on screen this frame.
    pub fn observe(&mut self, id: &SharedString) {
        self.seen.insert(id.clone());
    }

    pub fn set_hovered(&mut self, id: impl Into<SharedString>, hovered: bool) {
        let id = id.into();
        if hovered {
            self.hovered.insert(id);
        } else {
            self.hovered.remove(&id);
        }
    }

    pub fn set_pressed(&mut self, id: Option<SharedString>) {
        self.pressed = id;
    }

    pub fn release(&mut self, id: &str) {
        if self.pressed.as_deref() == Some(id) {
            self.pressed = None;
        }
    }

    pub fn hovered(&self, id: &str) -> bool {
        self.hovered.contains(id)
    }

    pub fn pressed(&self, id: &str) -> bool {
        self.pressed.as_deref() == Some(id)
    }

    /// Whether any value is still easing; the view keeps requesting frames until not.
    pub fn animating(&self) -> bool {
        self.tweens.values().any(|tween| tween.progress(self.now) < 1.0)
    }

    fn track(&mut self, key: &str, target: [f32; 4], ms: u64) -> [f32; 4] {
        let now = self.now;
        let duration = if self.reduce { Duration::ZERO } else { Duration::from_millis(ms) };
        if !self.touched.contains(key) {
            self.touched.insert(SharedString::from(key.to_string()));
        }
        match self.tweens.get_mut(key) {
            Some(tween) if tween.to == target => tween.sample(now),
            Some(tween) => {
                // Retarget from wherever the value is now, like an interrupted CSS transition.
                let from = tween.sample(now);
                *tween = Tween { from, to: target, start: now, duration };
                tween.sample(now)
            }
            None => {
                // First sighting: start at rest, no transition on first paint.
                let tween = Tween { from: target, to: target, start: now, duration: Duration::ZERO };
                self.tweens.insert(key.to_string().into(), tween);
                target
            }
        }
    }

    /// Eases a scalar toward `target`.
    pub fn value(&mut self, key: &str, target: f32, ms: u64) -> f32 {
        self.track(key, [target, 0.0, 0.0, 0.0], ms)[0]
    }

    /// 0 → 1 while `on`, easing both ways.
    pub fn flag(&mut self, key: &str, on: bool, ms: u64) -> f32 {
        self.value(key, if on { 1.0 } else { 0.0 }, ms)
    }

    /// Eases a color (0xRRGGBBAA) toward `target`, interpolating premultiplied sRGB as CSS does.
    pub fn color(&mut self, key: &str, target: u32, ms: u64) -> Hsla {
        let c = rgba(target);
        let premultiplied = [c.r * c.a, c.g * c.a, c.b * c.a, c.a];
        let [r, g, b, a] = self.track(key, premultiplied, ms);
        unpremultiply(r, g, b, a)
    }
}

fn unpremultiply(r: f32, g: f32, b: f32, a: f32) -> Hsla {
    if a <= 0.0 {
        return Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }.into();
    }
    Rgba { r: r / a, g: g / a, b: b / a, a }.into()
}

/// Mixes two 0xRRGGBBAA colors in premultiplied sRGB; `t` = 0 gives `from`.
pub fn mix(from: u32, to: u32, t: f32) -> Hsla {
    mix_c(rgba(from).into(), rgba(to).into(), t)
}

/// [`mix`] for colors that are already eased or mixed.
pub fn mix_c(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (from.into(), to.into());
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    let alpha = lerp(a.a, b.a);
    unpremultiply(lerp(a.r * a.a, b.r * b.a), lerp(a.g * a.a, b.g * b.a), lerp(a.b * a.a, b.b * b.a), alpha)
}

/// Cross-fades two shadow lists: `from` fades out while `to` fades in.
///
/// CSS can only interpolate shadow lists whose entries match up (same count, same
/// inset-ness) and otherwise snaps; a cross-fade is smooth for any pair.
pub fn blend_shadows(from: Vec<BoxShadow>, to: Vec<BoxShadow>, t: f32) -> Vec<BoxShadow> {
    let fade = |shadows: Vec<BoxShadow>, k: f32| {
        shadows.into_iter().filter_map(move |mut shadow| {
            shadow.color.a *= k;
            (shadow.color.a > 0.002).then_some(shadow)
        })
    };
    fade(from, 1.0 - t).chain(fade(to, t)).collect()
}

/// CSS `ease`, i.e. `cubic-bezier(.25, .1, .25, 1)`.
pub fn css_ease(x: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, x)
}

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let curve = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    let slope = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * a + 6.0 * u * t * (b - a) + 3.0 * t * t * (1.0 - b)
    };
    // Newton's method on x(t) = x, with bisection as the fallback when the slope flattens.
    let mut t = x;
    for _ in 0..8 {
        let error = curve(x1, x2, t) - x;
        if error.abs() < 1e-5 {
            return curve(y1, y2, t);
        }
        let d = slope(x1, x2, t);
        if d.abs() < 1e-6 {
            break;
        }
        t = (t - error / d).clamp(0.0, 1.0);
    }
    let (mut low, mut high) = (0.0f32, 1.0f32);
    t = x;
    for _ in 0..24 {
        if curve(x1, x2, t) < x {
            low = t;
        } else {
            high = t;
        }
        t = (low + high) * 0.5;
    }
    curve(y1, y2, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_matches_css_reference_points() {
        assert_eq!(css_ease(0.0), 0.0);
        assert_eq!(css_ease(1.0), 1.0);
        // Chrome's `ease` at 50% progress is ~0.8024.
        assert!((css_ease(0.5) - 0.8024).abs() < 0.002, "{}", css_ease(0.5));
        assert!(css_ease(0.25) < css_ease(0.5));
    }

    #[test]
    fn first_sighting_does_not_animate() {
        let mut motion = Motion::new();
        motion.begin_frame(false);
        assert_eq!(motion.flag("key", true, FADE_MS), 1.0);
        assert!(!motion.animating());
    }

    #[test]
    fn retarget_starts_from_current_value() {
        let mut motion = Motion::new();
        motion.begin_frame(false);
        assert_eq!(motion.flag("key", false, FADE_MS), 0.0);
        assert_eq!(motion.flag("key", true, FADE_MS), 0.0);
        assert!(motion.animating());
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut motion = Motion::new();
        motion.begin_frame(true);
        motion.flag("key", false, FADE_MS);
        motion.begin_frame(true);
        assert_eq!(motion.flag("key", true, FADE_MS), 1.0);
    }

    #[test]
    fn controls_that_leave_the_screen_drop_hover_and_reset() {
        let mut motion = Motion::new();
        let id = SharedString::from("insert");
        motion.begin_frame(false);
        motion.observe(&id);
        motion.set_hovered(id.clone(), true);
        motion.flag("insert:hover", true, FADE_MS);
        motion.end_frame();

        motion.begin_frame(false); // the button is gone this frame
        motion.end_frame();
        assert!(!motion.hovered("insert"));

        motion.begin_frame(false); // back again: at rest, no transition
        motion.observe(&id);
        assert_eq!(motion.flag("insert:hover", motion.hovered("insert"), FADE_MS), 0.0);
        assert!(!motion.end_frame());
    }

    #[test]
    fn premultiplied_mix_keeps_hue_when_fading_out() {
        let half = mix(0xff4d00ff, 0x00000000, 0.5);
        let rgb: Rgba = half.into();
        assert!((rgb.a - 0.5).abs() < 0.01);
        assert!((rgb.r - 1.0).abs() < 0.01, "{rgb:?}");
    }
}
