//! The Settings page: themes, colors, font, size, layout and tabs.

use super::*;
use theme::{Colors, Settings, PRESETS, TABS};

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    egui::Frame::none()
        .fill(theme::card())
        .rounding(theme::rounding())
        .inner_margin(18.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(760.0));
            ui.label(RichText::new(title).font(bold(18.0)).color(theme::text()));
            ui.add_space(10.0);
            body(ui);
        });
    ui.add_space(14.0);
}

fn row(ui: &mut Ui, label: &str, body: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(230.0, 26.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(15.0), theme::subtle());
        body(ui);
    });
    ui.add_space(6.0);
}

/// A clickable preview of a color theme.
fn preset_tile(ui: &mut Ui, name: &str, c: &Colors, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(126.0, 64.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let r = theme::rounding() * 0.8;
    p.rect_filled(rect, r, rgb(c.bg));
    p.rect_filled(rect.shrink(6.0), r * 0.7, rgb(c.panel));
    p.circle_filled(pos2(rect.left() + 24.0, rect.center().y), 10.0, rgb(c.accent));
    p.text(pos2(rect.left() + 42.0, rect.center().y - 7.0), Align2::LEFT_CENTER, name, bold(14.0), rgb(c.text));
    p.text(pos2(rect.left() + 42.0, rect.center().y + 10.0), Align2::LEFT_CENTER, "Aa", FontId::proportional(12.0), rgb(c.subtle));
    let stroke = if selected {
        Stroke::new(2.5_f32, theme::accent())
    } else if resp.hovered() {
        Stroke::new(1.5_f32, theme::subtle())
    } else {
        Stroke::new(1.0_f32, theme::faint())
    };
    p.rect_stroke(rect, r, stroke);
    resp.clicked()
}

impl SpotApp {
    /// Applies any changed settings and saves them.
    pub(crate) fn apply_settings(&mut self, ctx: &egui::Context) {
        if self.applied.as_ref() == Some(&self.settings) {
            return;
        }
        self.settings.fix();
        if self.settings.font != self.applied_font {
            theme::apply_font(ctx, &self.settings.font);
            self.applied_font = self.settings.font.clone();
        }
        theme::apply(ctx, &self.settings);
        theme::save(&self.settings);
        self.applied = Some(self.settings.clone());
    }

    pub(crate) fn ui_settings(&mut self, ui: &mut Ui) {
        let fonts = theme::available_fonts();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(24.0, 4.0)).show(ui, |ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Settings").font(bold(34.0)).color(theme::text()));
                ui.add_space(4.0);
                ui.label(RichText::new("Make spot look and work the way you like. Changes apply right away and are saved.").color(theme::subtle()).size(15.0));
                ui.add_space(16.0);
                let s = &mut self.settings;

                section(ui, "Theme", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                        for (name, c) in PRESETS {
                            if preset_tile(ui, name, c, s.colors == *c) {
                                s.colors = *c;
                            }
                        }
                    });
                    ui.add_space(10.0);
                    if ui.button("🎲  Surprise me").on_hover_text("Make a random new color theme").clicked() {
                        s.colors = random_colors();
                    }
                });

                section(ui, "Colors", |ui| {
                    ui.label(RichText::new("Click a color to change it.").color(theme::subtle()));
                    ui.add_space(8.0);
                    let c = &mut s.colors;
                    for (label, v) in [
                        ("Accent (buttons, highlights)", &mut c.accent),
                        ("Background", &mut c.bg),
                        ("Panels", &mut c.panel),
                        ("Cards and buttons", &mut c.card),
                        ("Text", &mut c.text),
                        ("Secondary text", &mut c.subtle),
                    ] {
                        row(ui, label, |ui| {
                            let r = egui::color_picker::color_edit_button_srgb(ui, v);
                            ui.painter().rect_stroke(r.rect.expand(1.0), 3.0, Stroke::new(1.0_f32, theme::subtle()));
                        });
                    }
                    let panel = s.colors.panel;
                    for (label, opt) in [("Sidebar", &mut s.sidebar_color), ("Player bar", &mut s.player_color)] {
                        row(ui, label, |ui| {
                            let mut custom = opt.is_some();
                            if ui.checkbox(&mut custom, "Own color").changed() {
                                *opt = if custom { Some(panel) } else { None };
                            }
                            if let Some(c) = opt {
                                let r = egui::color_picker::color_edit_button_srgb(ui, c);
                                ui.painter().rect_stroke(r.rect.expand(1.0), 3.0, Stroke::new(1.0_f32, theme::subtle()));
                            }
                        });
                    }
                });

                section(ui, "Text", |ui| {
                    row(ui, "Font", |ui| {
                        egui::ComboBox::new("font_pick", "")
                            .selected_text(s.font.clone())
                            .width(220.0)
                            .show_ui(ui, |ui| {
                                for f in &fonts {
                                    ui.selectable_value(&mut s.font, f.to_string(), *f);
                                }
                            });
                    });
                    row(ui, "Size of everything", |ui| {
                        if ui.button("  −  ").clicked() {
                            s.ui_scale = ((s.ui_scale - 0.1) * 10.0).round() / 10.0;
                        }
                        ui.label(RichText::new(format!("{:.0}%", s.ui_scale * 100.0)).color(theme::text()).size(15.0));
                        if ui.button("  +  ").clicked() {
                            s.ui_scale = ((s.ui_scale + 0.1) * 10.0).round() / 10.0;
                        }
                        if ui.button("Normal").clicked() {
                            s.ui_scale = 1.0;
                        }
                    });
                });

                section(ui, "Layout", |ui| {
                    row(ui, "Sidebar", |ui| {
                        ui.radio_value(&mut s.sidebar_right, false, "Left");
                        ui.radio_value(&mut s.sidebar_right, true, "Right");
                    });
                    row(ui, "Player bar", |ui| {
                        ui.radio_value(&mut s.player_top, false, "Bottom");
                        ui.radio_value(&mut s.player_top, true, "Top");
                    });
                    row(ui, "Sidebar width", |ui| {
                        ui.add(egui::Slider::new(&mut s.sidebar_width, 190.0..=400.0).show_value(false));
                    });
                    row(ui, "Corner roundness", |ui| {
                        ui.add(egui::Slider::new(&mut s.rounding, 0.0..=20.0).show_value(false));
                    });
                    row(ui, "Playlists in sidebar", |ui| {
                        ui.checkbox(&mut s.show_playlists, "Show");
                    });
                });

                section(ui, "Tabs", |ui| {
                    ui.label(RichText::new("Choose which tabs show in the sidebar and their order. Settings is always there.").color(theme::subtle()));
                    ui.add_space(8.0);
                    let n = s.tabs.len();
                    let mut swap: Option<(usize, usize)> = None;
                    for i in 0..n {
                        let id = s.tabs[i].id.clone();
                        let (icon, name) = TABS.iter().find(|t| t.0 == id).map(|t| (t.1, t.2)).unwrap_or(("", ""));
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(i > 0, |ui| {
                                if ui.button("↑").on_hover_text("Move up").clicked() {
                                    swap = Some((i, i - 1));
                                }
                            });
                            ui.add_enabled_ui(i + 1 < n, |ui| {
                                if ui.button("↓").on_hover_text("Move down").clicked() {
                                    swap = Some((i, i + 1));
                                }
                            });
                            ui.add_space(6.0);
                            ui.checkbox(&mut s.tabs[i].shown, format!("{}  {}", icon, name));
                        });
                        ui.add_space(2.0);
                    }
                    if let Some((a, b)) = swap {
                        s.tabs.swap(a, b);
                    }
                });

                section(ui, "Discord", |ui| {
                    row(ui, "Show on Discord", |ui| {
                        ui.checkbox(&mut s.discord, "Show \"Listening to spot\" and your song on your profile");
                    });
                    if s.discord {
                        row(ui, "Discord Application ID", |ui| {
                            ui.add(egui::TextEdit::singleline(&mut s.discord_app_id).hint_text("paste the ID here").desired_width(220.0));
                            if !s.discord_app_id.is_empty() {
                                ui.label(RichText::new("✔").color(theme::accent()));
                            }
                        });
                        if s.discord_app_id.is_empty() {
                            ui.label(
                                RichText::new(
                                    "One-time setup: go to discord.com/developers/applications, click New Application and name it spot. \
                                     Under Rich Presence → Art Assets, upload spot's logo and name it spot. \
                                     Then copy the Application ID from General Information and paste it above.",
                                )
                                .color(theme::subtle()),
                            );
                        }
                    }
                });

                section(ui, "Reset", |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Reset colors").clicked() {
                            s.colors = Settings::default().colors;
                        }
                        if ui.button("Reset everything").clicked() {
                            *s = Settings::default();
                        }
                    });
                });
                ui.add_space(20.0);
            });
        });
    }
}

/// A random dark theme built around one color.
fn random_colors() -> Colors {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let h: f32 = rng.gen();
    let hsv = |s: f32, v: f32| -> [u8; 3] {
        let c: Color32 = egui::ecolor::Hsva::new(h, s, v, 1.0).into();
        [c.r(), c.g(), c.b()]
    };
    Colors {
        bg: hsv(0.45, 0.05),
        panel: hsv(0.40, 0.10),
        card: hsv(0.35, 0.18),
        text: hsv(0.05, 0.97),
        subtle: hsv(0.18, 0.72),
        accent: hsv(rng.gen_range(0.55..0.85), rng.gen_range(0.85..1.0)),
    }
}
