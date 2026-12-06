// Frame-rate independent animation helpers for NodCode.
//
// Every value here is driven by delta time, so the same motion looks identical
// on a 280 Hz display and on a 30 Hz display. Callers only need to feed the
// clamped `dt` into the helpers and call `repaint_while` while motion is live.
use egui::Context;

/// Smallest frame delta we integrate: one frame at 280 Hz.
pub const MIN_DT: f32 = 1.0 / 280.0;
/// Largest frame delta we integrate: one frame at 30 Hz.
pub const MAX_DT: f32 = 1.0 / 30.0;
/// Default critically damped stiffness for springs.
pub const STIFFNESS: f32 = 280.0;

/// Returns the frame delta clamped to the animation-safe window.
pub fn dt(ctx: &Context) -> f32 {
    ctx.input(|input| input.stable_dt).clamp(MIN_DT, MAX_DT)
}

/// Exponential ease-out towards `target`, independent of frame rate.
pub fn smooth_lerp(current: f32, target: f32, speed: f32, dt: f32) -> f32 {
    let step = dt.clamp(MIN_DT, MAX_DT);
    let factor = 1.0 - (-speed.max(0.0) * step).exp();
    current + (target - current) * factor
}

/// Advances a critically damped spring towards `target`.
///
/// Returns the new position. `velocity` is updated in place, so a slide keeps
/// its momentum when the target changes mid-flight.
pub fn spring_step(
    value: &mut f32,
    velocity: &mut f32,
    target: f32,
    stiffness: f32,
    dt: f32,
) -> f32 {
    let step = dt.clamp(MIN_DT, MAX_DT);
    let stiffness = stiffness.max(1.0);
    let damping = 2.0 * stiffness.sqrt();
    let acceleration = -stiffness * (*value - target) - damping * *velocity;
    *velocity += acceleration * step;
    *value += *velocity * step;

    if (*value - target).abs() < 0.0005 && velocity.abs() < 0.01 {
        *value = target;
        *velocity = 0.0;
    }
    *value
}

/// A one-pole transition with a persisted current value and target.
#[derive(Clone, Copy, Debug)]
pub struct Transition {
    value: f32,
    target: f32,
    speed: f32,
}

impl Transition {
    /// Creates a transition parked at `value`.
    pub fn new(value: f32, speed: f32) -> Self {
        Self {
            value,
            target: value,
            speed,
        }
    }

    /// Current animated value.
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Updates the target, returning true when the value moved.
    pub fn set(&mut self, target: f32) -> bool {
        let changed = (self.target - target).abs() > f32::EPSILON;
        self.target = target;
        changed
    }

    /// Restarts the transition from a new value, used when a view appears.
    pub fn restart_from(&mut self, value: f32) {
        self.value = value;
        self.target = value;
    }

    /// Advances the transition by one frame, returning true while it moves.
    pub fn update(&mut self, dt: f32) -> bool {
        if (self.value - self.target).abs() <= 0.0005 {
            self.value = self.target;
            return false;
        }
        self.value = smooth_lerp(self.value, self.target, self.speed, dt);
        (self.value - self.target).abs() > 0.0005
    }

    /// True while the transition is still catching up with its target.
    pub fn active(&self) -> bool {
        (self.value - self.target).abs() > 0.0005
    }
}

/// Requests another frame only while an animation is actually running.
pub fn repaint_while(ctx: &Context, active: bool) {
    if active {
        ctx.request_repaint();
    }
}
