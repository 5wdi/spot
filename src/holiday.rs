//! The Christmas theme: its colors, snow, lights and a hat for the logo.
//! Only there from December 1 to January 6.

use super::*;
use std::f32::consts::TAU;
use std::time::SystemTime;
use theme::Colors;

pub const COLORS: Colors = Colors { bg: [6, 17, 14], panel: [11, 30, 24], card: [22, 52, 42], text: [255, 250, 242], subtle: [176, 204, 190], accent: [226, 48, 66] };
pub const LAST_DAY: &str = "January 6";
const BULBS: [[u8; 3]; 5] = [[255, 77, 94], [255, 200, 87], [61, 220, 132], [77, 184, 255], [192, 139, 255]];
const SNOW: Color32 = Color32::from_rgb(238, 244, 255);

/// (month, day) of a number of days since 1970.
fn month_day(days: i64) -> (i64, i64) {
    let z = days + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    (if mp < 10 { mp + 3 } else { mp - 9 }, doy - (153 * mp + 2) / 5 + 1)
}

fn is_season(days: i64) -> bool {
    matches!(month_day(days), (12, _) | (1, 1..=6))
}

/// Whether the Christmas theme can be used today.
pub fn season() -> bool {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    cfg!(test) || is_season((secs / 86_400) as i64)
}

static SHOWING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set(on: bool) {
    SHOWING.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the theme is on right now, for the drawing code.
pub fn showing() -> bool {
    SHOWING.load(std::sync::atomic::Ordering::Relaxed)
}

/// The same "random" number from 0 to 1 every time, for flake `i`.
fn pick(i: usize, salt: usize) -> f32 {
    let mut x = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (salt as u64 + 1).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    x = (x ^ (x >> 31)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 29;
    (x % 10_000) as f32 / 10_000.0
}

/// Falling snow. Give it the whole window, so it's one snowfall behind every box.
pub fn snow(p: &Painter, window: Rect, time: f64) {
    let clip = p.clip_rect().expand(8.0);
    let count = ((window.area() / 13_000.0) as usize).clamp(30, 130);
    for i in 0..count {
        let near = pick(i, 0);
        let high = window.height() + 40.0;
        let y = (pick(i, 1) as f64 * high as f64 + time * (16.0 + near as f64 * 34.0)).rem_euclid(high as f64) as f32 - 20.0;
        let sway = ((time * (0.35 + pick(i, 2) as f64 * 0.5) + i as f64).sin() as f32) * (8.0 + near * 16.0);
        let at = window.min + vec2(pick(i, 3) * window.width() + sway, y);
        if !clip.contains(at) {
            continue;
        }
        let color = SNOW.gamma_multiply(0.16 + near * 0.34);
        if i % 9 == 0 {
            // a real flake with six arms, turning slowly
            let (size, turn) = (4.0 + near * 4.5, (time * 0.35 + i as f64) as f32);
            for k in 0..3 {
                let a = turn + k as f32 * TAU / 6.0;
                let arm = vec2(a.cos(), a.sin()) * size;
                p.line_segment([at - arm, at + arm], Stroke::new(1.2_f32, color));
            }
        } else {
            p.circle_filled(at, 1.1 + near * 2.0, color);
        }
    }
}

/// A soft round light that fades out to nothing.
fn glow(p: &Painter, c: Pos2, r: f32, color: Color32) {
    let mut m = egui::Mesh::default();
    m.colored_vertex(c, color);
    const N: u32 = 20;
    for i in 0..N {
        let a = i as f32 / N as f32 * TAU;
        m.colored_vertex(c + vec2(a.cos(), a.sin()) * r, Color32::TRANSPARENT);
        m.add_triangle(0, 1 + i, 1 + (i + 1) % N);
    }
    p.add(egui::Shape::mesh(m));
}

/// A string of lights hanging along the top of this box.
pub fn lights(p: &Painter, top: Rect, time: f64) {
    let spans = (top.width() / 250.0).round().max(1.0) as usize;
    let long = top.width() / spans as f32;
    let sag = 13.0;
    let hang = |x: f32| {
        let t = (x / long).fract();
        top.min + vec2(x, 2.0 + 4.0 * sag * t * (1.0 - t))
    };
    let steps = spans * 14;
    let wire: Vec<Pos2> = (0..=steps).map(|i| hang(top.width() * i as f32 / steps as f32 - if i == steps { 0.01 } else { 0.0 })).collect();
    p.add(egui::Shape::line(wire, Stroke::new(1.8_f32, Color32::from_rgb(32, 92, 62))));
    let each = (long / 42.0).round().max(1.0) as usize;
    for i in 0..spans * each {
        let x = (i as f32 + 0.5) * long / each as f32;
        let at = hang(x);
        let [r, g, b] = BULBS[i % 5];
        let color = Color32::from_rgb(r, g, b);
        let bright = 0.5 + 0.5 * ((time * 1.9 + (i % 3) as f64 * 2.1).sin() as f32);
        glow(p, at + vec2(0.0, 8.0), 19.0, color.gamma_multiply(0.10 + 0.34 * bright));
        p.add(egui::Shape::ellipse_filled(at + vec2(0.0, 8.5), vec2(3.6, 5.6), darken(color, 0.45 + 0.55 * bright)));
        p.circle_filled(at + vec2(-1.0, 7.0), 1.1, Color32::WHITE.gamma_multiply(0.25 + 0.6 * bright));
        p.rect_filled(Rect::from_center_size(at + vec2(0.0, 2.0), vec2(4.6, 4.6)), 1.0, Color32::from_rgb(24, 70, 48));
    }
}

/// Snow lying along the top edge of this box.
pub fn bank(p: &Painter, r: Rect) {
    let deep = |x: f32| 6.5 + 2.4 * (x / 31.0).sin() + 1.7 * (x / 13.0 + 1.0).sin() + 1.2 * (x / 71.0).cos();
    let mut m = egui::Mesh::default();
    let n = (r.width() / 5.0).ceil() as u32;
    let mut edge = vec![];
    for i in 0..=n {
        let x = (i as f32 * 5.0).min(r.width());
        m.colored_vertex(pos2(r.left() + x, r.top()), SNOW);
        m.colored_vertex(pos2(r.left() + x, r.top() + deep(x)), Color32::from_rgb(208, 220, 246));
        edge.push(pos2(r.left() + x, r.top() + deep(x)));
        if i > 0 {
            let k = i * 2;
            m.add_triangle(k - 2, k, k - 1);
            m.add_triangle(k, k + 1, k - 1);
        }
    }
    p.add(egui::Shape::mesh(m));
    p.add(egui::Shape::line(edge, Stroke::new(1.5_f32, Color32::from_rgb(208, 220, 246))));
}

/// A Santa hat sitting on the top left of the logo.
pub fn hat(p: &Painter, logo: Rect) {
    let s = logo.width() / 40.0;
    let at = |x: f32, y: f32| logo.center() + vec2(x, y) * s;
    let red = Color32::from_rgb(217, 39, 70);
    p.add(egui::Shape::convex_polygon(vec![at(-15.0, -8.0), at(-9.0, -19.0), at(-2.0, -22.0), at(5.0, -19.0), at(6.0, -13.0)], red, Stroke::NONE));
    p.add(egui::Shape::convex_polygon(vec![at(0.0, -21.5), at(5.0, -19.5), at(12.0, -13.5), at(4.0, -15.0)], darken(red, 0.82), Stroke::NONE));
    for k in 0..5 {
        p.circle_filled(at(-16.0 + k as f32 * 5.6, -7.2 - k as f32 * 1.5), 3.3 * s, SNOW);
    }
    p.circle_filled(at(12.0, -12.0), 3.4 * s, SNOW);
}

/// Candy cane stripes for the filled part of a bar.
pub fn candy(p: &Painter, r: Rect) {
    if r.width() < 1.0 {
        return;
    }
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    p.rect_filled(r, r.height() / 2.0, Color32::from_rgb(250, 246, 246));
    let (h, red) = (r.height(), Color32::from_rgb(226, 48, 66));
    let mut x = r.left() - h;
    while x < r.right() {
        p.add(egui::Shape::convex_polygon(vec![pos2(x + h, r.top()), pos2(x + h + 6.0, r.top()), pos2(x + 6.0, r.bottom()), pos2(x, r.bottom())], red, Stroke::NONE));
        x += 12.0;
    }
}

/// What someone did with the Christmas card.
#[derive(PartialEq)]
pub enum Pick {
    Nothing,
    Switch,
    Hide,
}

/// The card that turns the theme on and off.
pub fn card(ui: &mut Ui, on: bool, can_hide: bool, time: f64) -> Pick {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::hover());
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    p.rect_filled(r, theme::rounding().max(10.0), Color32::from_rgb(18, 62, 46));
    snow(&p, r, time);
    lights(&p, r.shrink2(vec2(8.0, 0.0)), time);
    let words = ui.painter().with_clip_rect(Rect::from_min_max(r.min, pos2(r.right() - 190.0, r.bottom())).intersect(ui.clip_rect()));
    words.text(pos2(r.left() + 24.0, r.top() + 56.0), Align2::LEFT_CENTER, if on { "Merry Christmas!" } else { "The Christmas theme is here" }, bold(21.0), Color32::WHITE);
    words.text(pos2(r.left() + 24.0, r.top() + 84.0), Align2::LEFT_CENTER, if r.width() > 700.0 { format!("Snow, lights and a Santa hat. Only here until {LAST_DAY}.") } else { format!("Only here until {LAST_DAY}.") }, FontId::proportional(14.5), Color32::from_rgb(200, 226, 212));
    let b = Rect::from_center_size(pos2(r.right() - if can_hide { 116.0 } else { 88.0 }, r.top() + 72.0), vec2(124.0, 42.0));
    let br = icon_hit(ui, b, "christmas");
    let f = fx::hover(ui, &br) - fx::press(ui, &br);
    p.rect_filled(b.expand(1.5 * f), 24.0, fx::blend(Color32::from_rgb(226, 48, 66), Color32::from_rgb(244, 74, 92), f));
    p.text(b.center(), Align2::CENTER_CENTER, if on { "Turn it off" } else { "Turn it on" }, bold(15.0), Color32::WHITE);
    if can_hide {
        let c = pos2(r.right() - 28.0, r.top() + 72.0);
        let x = icon_hit(ui, Rect::from_center_size(c, vec2(32.0, 32.0)), "christmas_x").on_hover_text("Hide this. It stays in Settings");
        let line = Stroke::new(1.8_f32, Color32::WHITE.gamma_multiply(0.55 + 0.45 * fx::hover(ui, &x)));
        p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], line);
        p.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], line);
        if x.clicked() {
            return Pick::Hide;
        }
    }
    if br.clicked() { Pick::Switch } else { Pick::Nothing }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_around_christmas() {
        // 2026-12-17 is day 20804
        assert_eq!(month_day(20_804), (12, 17));
        assert_eq!(month_day(0), (1, 1));
        assert!(is_season(20_804));
        assert!(!is_season(20_804 - 17)); // November 30
        assert!(is_season(20_804 - 16)); // December 1
        assert!(is_season(20_804 + 20)); // January 6
        assert!(!is_season(20_804 + 21)); // January 7
    }
}
