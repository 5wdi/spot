//! Look-and-feel settings: colors, font, size, layout and tab order.
//! Saved to %APPDATA%\spot\settings.json and applied live.

use eframe::egui::{self, Color32, FontFamily, Stroke};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::RwLock;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Colors {
    pub bg: [u8; 3],
    pub panel: [u8; 3],
    pub card: [u8; 3],
    pub text: [u8; 3],
    pub subtle: [u8; 3],
    pub accent: [u8; 3],
}

pub const PRESETS: &[(&str, Colors)] = &[
    ("spot", Colors { bg: [8, 8, 10], panel: [19, 19, 23], card: [36, 36, 42], text: [242, 242, 246], subtle: [165, 165, 175], accent: [139, 92, 246] }),
    ("Halo", Colors { bg: [0, 0, 0], panel: [12, 12, 12], card: [30, 30, 30], text: [245, 245, 245], subtle: [160, 160, 160], accent: [255, 255, 255] }),
    ("Midnight", Colors { bg: [6, 10, 20], panel: [14, 20, 36], card: [28, 38, 62], text: [236, 242, 255], subtle: [150, 165, 195], accent: [64, 156, 255] }),
    ("Forest", Colors { bg: [7, 12, 9], panel: [15, 24, 18], card: [30, 44, 34], text: [236, 246, 238], subtle: [150, 175, 155], accent: [46, 204, 113] }),
    ("Sunset", Colors { bg: [14, 8, 8], panel: [26, 16, 16], card: [48, 30, 30], text: [252, 240, 236], subtle: [190, 160, 150], accent: [255, 120, 64] }),
    ("Rose", Colors { bg: [12, 8, 10], panel: [24, 16, 20], card: [44, 30, 36], text: [250, 238, 242], subtle: [185, 155, 165], accent: [244, 63, 130] }),
    ("Ocean", Colors { bg: [3, 14, 22], panel: [8, 26, 38], card: [16, 44, 62], text: [230, 248, 255], subtle: [140, 180, 200], accent: [0, 200, 210] }),
    ("Neon", Colors { bg: [6, 2, 14], panel: [16, 8, 30], card: [34, 18, 58], text: [250, 240, 255], subtle: [180, 150, 210], accent: [255, 40, 220] }),
    ("Gold", Colors { bg: [12, 10, 6], panel: [24, 20, 12], card: [44, 38, 24], text: [255, 248, 230], subtle: [190, 175, 140], accent: [240, 190, 60] }),
    ("Mint", Colors { bg: [6, 14, 13], panel: [12, 26, 24], card: [24, 46, 42], text: [235, 255, 250], subtle: [150, 190, 180], accent: [80, 240, 190] }),
    ("Lavender", Colors { bg: [14, 11, 20], panel: [26, 21, 36], card: [46, 38, 62], text: [246, 240, 255], subtle: [180, 168, 205], accent: [190, 150, 255] }),
    ("Crimson", Colors { bg: [12, 4, 6], panel: [26, 10, 13], card: [48, 20, 25], text: [255, 236, 238], subtle: [200, 150, 158], accent: [230, 30, 60] }),
    ("Coffee", Colors { bg: [16, 11, 8], panel: [30, 22, 17], card: [52, 39, 30], text: [250, 238, 225], subtle: [190, 165, 140], accent: [210, 140, 80] }),
    ("Ice", Colors { bg: [10, 14, 20], panel: [20, 27, 37], card: [36, 47, 63], text: [240, 248, 255], subtle: [160, 180, 205], accent: [140, 210, 255] }),
    ("Light", Colors { bg: [228, 228, 234], panel: [248, 248, 251], card: [232, 232, 238], text: [22, 22, 28], subtle: [95, 95, 110], accent: [124, 58, 237] }),
];

/// (shown name, regular file, bold file) in C:\Windows\Fonts
pub const FONTS: &[(&str, &str, &str)] = &[
    ("Segoe UI", "segoeui.ttf", "segoeuib.ttf"),
    ("Arial", "arial.ttf", "arialbd.ttf"),
    ("Calibri", "calibri.ttf", "calibrib.ttf"),
    ("Verdana", "verdana.ttf", "verdanab.ttf"),
    ("Tahoma", "tahoma.ttf", "tahomabd.ttf"),
    ("Trebuchet MS", "trebuc.ttf", "trebucbd.ttf"),
    ("Georgia", "georgia.ttf", "georgiab.ttf"),
    ("Times New Roman", "times.ttf", "timesbd.ttf"),
    ("Consolas", "consola.ttf", "consolab.ttf"),
    ("Comic Sans MS", "comic.ttf", "comicbd.ttf"),
    ("Impact", "impact.ttf", "impact.ttf"),
];

/// Tabs that can be moved and hidden: (id, icon, name)
pub const TABS: &[(&str, &str, &str)] = &[
    ("home", "🏠", "Home"),
    ("search", "🔍", "Search"),
    ("songs", "🎵", "Songs"),
    ("liked", "♥", "Liked songs"),
    ("community", "🌐", "Community"),
    ("chat", "💬", "Chat"),
];

/// The tabs this version has.
fn tabs() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    TABS.iter().filter(|t| t.0 != "chat" || crate::community::CHAT_ON)
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct TabCfg {
    pub id: String,
    pub shown: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub colors: Colors,
    pub font: String,
    pub ui_scale: f32,
    pub rounding: f32,
    pub sidebar_right: bool,
    pub player_top: bool,
    pub sidebar_width: f32,
    pub show_playlists: bool,
    pub tabs: Vec<TabCfg>,
    /// own colors for the sidebar and player bar (None = same as panels / background)
    pub sidebar_color: Option<[u8; 3]>,
    pub player_color: Option<[u8; 3]>,
    /// show what you're listening to on your Discord profile
    pub discord: bool,
    /// Application ID from discord.com/developers (not secret)
    pub discord_app_id: String,
    /// look up covers online for songs that have none
    pub find_covers: bool,
    /// lyrics beside the songs, and how wide
    pub lyrics_open: bool,
    pub lyrics_width: f32,
    /// things fade and slide instead of jumping
    pub effects: bool,
    /// the Christmas theme, its snow and lights, and whether its card on Home was closed
    pub christmas: bool,
    pub snow: bool,
    pub christmas_hidden: bool,
    /// an icon on the desktop, and which spot.exe it opens
    pub desktop_icon: bool,
    pub icon_for: String,
    /// how the song list is sorted: a place in SORTS
    pub sort: usize,
}

pub const SORTS: &[&str] = &["Artist", "Title", "Album", "Newest", "Longest"];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            colors: PRESETS[0].1,
            font: "Segoe UI".into(),
            ui_scale: 1.0,
            rounding: 10.0,
            sidebar_right: false,
            player_top: false,
            sidebar_width: 264.0,
            show_playlists: true,
            tabs: tabs().map(|t| TabCfg { id: t.0.into(), shown: true }).collect(),
            sidebar_color: None,
            player_color: None,
            discord: true,
            discord_app_id: DISCORD_APP_ID.into(),
            find_covers: true,
            lyrics_open: false,
            lyrics_width: 400.0,
            effects: true,
            christmas: false,
            snow: true,
            christmas_hidden: false,
            desktop_icon: true,
            icon_for: String::new(),
            sort: 0,
        }
    }
}

/// spot's own Discord app (a public ID, not a secret), so Discord works for everyone with no setup.
pub const DISCORD_APP_ID: &str = "1582175680865763330";

impl Settings {
    /// Whether the Christmas theme is showing. It goes away by itself after the season.
    pub fn merry(&self) -> bool {
        self.christmas && crate::holiday::season()
    }
    /// The colors to show.
    pub fn look(&self) -> Colors {
        if self.merry() { crate::holiday::COLORS } else { self.colors }
    }
    /// Keeps the tab list complete if spot gained or lost tabs since it was saved.
    pub fn fix(&mut self) {
        self.tabs.retain(|t| tabs().any(|x| x.0 == t.id));
        for t in tabs() {
            if !self.tabs.iter().any(|x| x.id == t.0) {
                self.tabs.push(TabCfg { id: t.0.into(), shown: true });
            }
        }
        self.ui_scale = self.ui_scale.clamp(0.7, 1.6);
        self.rounding = self.rounding.clamp(0.0, 20.0);
        self.sidebar_width = self.sidebar_width.clamp(190.0, 400.0);
        self.lyrics_width = self.lyrics_width.clamp(300.0, 700.0);
        self.sort = self.sort.min(SORTS.len() - 1);
        self.discord_app_id.retain(|c| c.is_ascii_digit());
        if self.discord_app_id.is_empty() {
            self.discord_app_id = DISCORD_APP_ID.into();
        }
    }
}

fn path() -> PathBuf {
    crate::paths::config_dir().unwrap_or_else(std::env::temp_dir).join("spot").join("settings.json")
}

pub fn load() -> Settings {
    let mut s: Settings = std::fs::read_to_string(path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    s.fix();
    s
}

pub fn save(s: &Settings) {
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(p, t);
    }
}

// ---- current colors, read by the drawing code

static CUR: RwLock<Colors> = RwLock::new(Colors { bg: [8, 8, 10], panel: [19, 19, 23], card: [36, 36, 42], text: [242, 242, 246], subtle: [165, 165, 175], accent: [139, 92, 246] });
static ROUND: RwLock<f32> = RwLock::new(10.0);
/// (glass, sidebar color, player color) for the frames
static FRAMES: RwLock<(f32, Option<[u8; 3]>, Option<[u8; 3]>)> = RwLock::new((0.0, None, None));

fn cur() -> Colors {
    *CUR.read().unwrap()
}
fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> Color32 {
    let f = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    Color32::from_rgb(f(0), f(1), f(2))
}
/// Colors on the way from one theme to another.
pub fn between(a: &Colors, b: &Colors, t: f32) -> Colors {
    let f = |a, b| { let c = mix(a, b, t); [c.r(), c.g(), c.b()] };
    Colors { bg: f(a.bg, b.bg), panel: f(a.panel, b.panel), card: f(a.card, b.card), text: f(a.text, b.text), subtle: f(a.subtle, b.subtle), accent: f(a.accent, b.accent) }
}
pub fn is_light(c: [u8; 3]) -> bool {
    0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32 > 140.0
}

pub fn bg() -> Color32 { rgb(cur().bg) }
#[allow(dead_code)]
pub fn panel() -> Color32 { rgb(cur().panel) }
pub fn card() -> Color32 { rgb(cur().card) }
pub fn text() -> Color32 { rgb(cur().text) }
pub fn subtle() -> Color32 { rgb(cur().subtle) }
pub fn accent() -> Color32 { rgb(cur().accent) }
pub fn card_hover() -> Color32 { let c = cur(); mix(c.card, c.text, 0.08) }
pub fn row_hover() -> Color32 { let c = cur(); mix(c.panel, c.text, 0.09) }
pub fn faint() -> Color32 { let c = cur(); mix(c.panel, c.text, 0.27) }
/// Buttons, checkboxes and slider tracks on top of a card, from resting to pressed.
pub fn control(level: f32) -> Color32 { let c = cur(); mix(c.card, c.text, level) }
/// Fill for text boxes: a bit darker (or lighter) than cards.
pub fn field() -> Color32 { let c = cur(); mix(c.bg, c.panel, 0.5) }
/// Black or white, whichever reads better on the accent color.
pub fn on_accent() -> Color32 {
    if is_light(cur().accent) { Color32::BLACK } else { Color32::WHITE }
}
pub fn rounding() -> f32 { *ROUND.read().unwrap() }

fn with_glass(c: [u8; 3]) -> Color32 {
    let g = FRAMES.read().unwrap().0;
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], ((1.0 - g) * 255.0) as u8)
}
/// Fill for the big main panel (see-through when a background is on).
pub fn panel_fill() -> Color32 { with_glass(cur().panel) }
/// Fill for the sidebar box.
pub fn sidebar_fill() -> Color32 { with_glass(FRAMES.read().unwrap().1.unwrap_or(cur().panel)) }
/// Fill behind the player bar.
pub fn player_fill() -> Color32 {
    let (g, _, pc) = *FRAMES.read().unwrap();
    match pc {
        Some(c) => Color32::from_rgba_unmultiplied(c[0], c[1], c[2], ((1.0 - g) * 255.0) as u8),
        None if g > 0.0 => with_glass(cur().bg),
        None => bg(),
    }
}
/// Fill behind everything (clear when a background is showing).
pub fn back_fill() -> Color32 {
    if FRAMES.read().unwrap().0 > 0.0 { Color32::TRANSPARENT } else { bg() }
}

/// Applies colors, roundness and size. Cheap; call whenever settings change.
pub fn apply(ctx: &egui::Context, s: &Settings, c: Colors) {
    crate::fx::set_on(s.effects);
    *CUR.write().unwrap() = c;
    *ROUND.write().unwrap() = s.rounding;
    let glass = 0.0;
    // Christmas brings all of its own colors
    let own = if s.merry() { (None, None) } else { (s.sidebar_color, s.player_color) };
    *FRAMES.write().unwrap() = (glass, own.0, own.1);
    let mut v = if is_light(c.bg) { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = bg();
    v.window_fill = card();
    v.extreme_bg_color = field();
    v.faint_bg_color = card();
    v.selection.bg_fill = accent();
    v.selection.stroke = Stroke::new(1.0_f32, on_accent());
    v.hyperlink_color = accent();
    let r = s.rounding;
    v.window_rounding = r.into();
    v.menu_rounding = (r * 0.8).into();
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.rounding = (r * 0.8).into();
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, text());
    v.widgets.inactive.weak_bg_fill = card();
    v.widgets.inactive.bg_fill = card();
    v.widgets.hovered.weak_bg_fill = card_hover();
    v.widgets.hovered.bg_fill = card_hover();
    v.widgets.active.weak_bg_fill = mix(c.card, c.text, 0.18);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, text());
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, text());
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, text());
    v.override_text_color = None;
    ctx.set_visuals(v);
    ctx.style_mut(|st| {
        st.spacing.button_padding = egui::vec2(14.0, 7.0);
        st.spacing.menu_margin = egui::Margin::same(8.0);
        st.animation_time = if s.effects { 0.12 } else { 0.0 };
    });
    ctx.options_mut(|o| o.line_scroll_speed = 60.0);
    if (ctx.zoom_factor() - s.ui_scale).abs() > 0.001 {
        ctx.set_zoom_factor(s.ui_scale);
    }
}

pub fn font_dir() -> PathBuf {
    PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts")
}

/// Fonts from the list that this PC actually has.
pub fn available_fonts() -> Vec<&'static str> {
    let d = font_dir();
    FONTS.iter().filter(|f| d.join(f.1).exists()).map(|f| f.0).collect()
}

/// Loads the chosen font (plus symbol and emoji fallbacks). Slower; call only when the font changes.
pub fn apply_font(ctx: &egui::Context, name: &str) {
    let mut fonts = egui::FontDefinitions::default();
    let defaults = fonts.families[&FontFamily::Proportional].clone();
    let dir = font_dir();
    let (_, reg_file, bold_file) = FONTS.iter().find(|f| f.0 == name).copied().unwrap_or(FONTS[0]);
    let mut load = |file: &str, key: &str| -> bool {
        match std::fs::read(dir.join(file)) {
            Ok(bytes) => {
                fonts.font_data.insert(key.into(), egui::FontData::from_owned(bytes));
                true
            }
            Err(_) => false,
        }
    };
    let has_reg = load(reg_file, "main") || load("segoeui.ttf", "main");
    let has_bold = load(bold_file, "main-bold") || load("segoeuib.ttf", "main-bold");
    let has_sym = load("seguisym.ttf", "sym");
    let has_emoji = load("seguiemj.ttf", "emoji");
    let mut regular = vec![];
    let mut boldf = vec![];
    if has_reg {
        regular.push("main".to_string());
    }
    if has_bold {
        boldf.push("main-bold".to_string());
    } else if has_reg {
        boldf.push("main".to_string());
    }
    regular.extend(defaults.clone());
    boldf.extend(defaults);
    for (ok, n) in [(has_sym, "sym"), (has_emoji, "emoji")] {
        if ok {
            regular.push(n.to_string());
            boldf.push(n.to_string());
        }
    }
    fonts.families.insert(FontFamily::Proportional, regular);
    fonts.families.insert(FontFamily::Name("bold".into()), boldf);
    ctx.set_fonts(fonts);
}
