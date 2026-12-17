//! Small movements: things fade, slide and grow instead of jumping.
//! Everything here asks for new frames only while something is moving.

use super::*;
use eframe::egui::emath::easing;
use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(true);

/// Follows the "Smooth effects" setting.
pub fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Goes from 0 to 1 while `yes`, and back, in this many seconds.
pub fn toggle(ctx: &egui::Context, id: egui::Id, yes: bool, secs: f32) -> f32 {
    if !on() {
        return if yes { 1.0 } else { 0.0 };
    }
    ctx.animate_bool_with_time_and_easing(id, yes, secs, easing::cubic_out)
}

/// How far the mouse-over look of something has faded in.
pub fn hover(ui: &Ui, r: &Response) -> f32 {
    hover_if(ui, r, r.hovered())
}

pub fn hover_if(ui: &Ui, r: &Response, yes: bool) -> f32 {
    toggle(ui.ctx(), r.id.with("hover"), yes, 0.14)
}

/// How far something is pressed in.
pub fn press(ui: &Ui, r: &Response) -> f32 {
    toggle(ui.ctx(), r.id.with("press"), r.is_pointer_button_down_on(), 0.09)
}

/// How many seconds this frame moves things on. Slow frames count as short
/// ones, so a page that takes a moment to load doesn't skip its opening.
pub fn step(ctx: &egui::Context) -> f32 {
    ctx.input(|i| i.stable_dt).min(1.0 / 30.0)
}

/// A value that glides towards `target`, quickly at first. Starts there.
pub fn glide(ctx: &egui::Context, id: egui::Id, target: f32) -> f32 {
    let old = ctx.data(|d| d.get_temp::<f32>(id)).filter(|_| on()).unwrap_or(target);
    let mut v = old + (target - old) * (1.0 - (-step(ctx) * 20.0).exp());
    if (v - target).abs() < 0.3 {
        v = target;
    } else {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, v));
    v
}

/// Counts up to 1 from the moment something opened.
#[derive(Clone, Copy)]
pub struct Opening(f32);

impl Opening {
    pub fn start() -> Self {
        Opening(0.0)
    }

    /// Call once per frame.
    pub fn tick(&mut self, ctx: &egui::Context, secs: f32) {
        if !on() {
            self.0 = 1.0;
        } else if self.0 < 1.0 {
            self.0 = (self.0 + step(ctx) / secs).min(1.0);
            ctx.request_repaint();
        }
    }

    pub fn done(&self) -> bool {
        self.0 >= 1.0
    }

    /// Fast at first, then settling.
    pub fn out(&self) -> f32 {
        easing::cubic_out(self.0)
    }

    /// Goes slightly past the end and comes back.
    pub fn pop(&self) -> f32 {
        if self.done() { 1.0 } else { easing::back_out(self.0) }
    }
}

pub fn between(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * t, a.max + (b.max - a.max) * t)
}

/// A blend of two colors.
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movements_arrive() {
        let ctx = egui::Context::default();
        let mut opening = Opening::start();
        let mut seen = vec![];
        for i in 0..60 {
            let input = egui::RawInput { time: Some(i as f64 / 60.0), ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                opening.tick(ctx, 0.3);
                seen.push(glide(ctx, egui::Id::new("g"), if i == 0 { 0.0 } else { 100.0 }));
            });
        }
        assert!(opening.done() && opening.out() == 1.0 && opening.pop() == 1.0);
        assert_eq!(seen[0], 0.0);
        assert!(seen[2] > 5.0 && seen[2] < 90.0, "{seen:?}");
        assert!(seen.windows(2).all(|w| w[1] >= w[0]), "{seen:?}");
        assert_eq!(*seen.last().unwrap(), 100.0);
    }
}
