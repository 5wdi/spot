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
            // normal controls are the card's own color, which can't be seen on a card
            let v = ui.visuals_mut();
            v.slider_trailing_fill = true;
            for (w, button, track) in [
                (&mut v.widgets.inactive, 0.10, 0.24),
                (&mut v.widgets.hovered, 0.18, 0.34),
                (&mut v.widgets.active, 0.26, 0.42),
                (&mut v.widgets.open, 0.18, 0.34),
            ] {
                w.weak_bg_fill = theme::control(button);
                w.bg_fill = theme::control(track);
            }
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

/// The sidebar width slider. The new width is used when you let go: changing it
/// during the drag would move the slider itself away from the mouse.
/// Returns the width being picked while dragging.
fn width_slider(ui: &mut Ui, width: &mut f32) -> Option<f32> {
    let id = ui.id().with("sidebar_width_pick");
    let mut pick = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(*width);
    let r = ui.add(egui::Slider::new(&mut pick, 190.0..=400.0).show_value(false));
    ui.label(RichText::new(format!("{:.0}", pick)).color(theme::subtle()));
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, pick));
        return Some(pick);
    }
    ui.data_mut(|d| d.remove::<f32>(id));
    if r.changed() || r.drag_stopped() {
        *width = pick;
    }
    None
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
            // saved once the mouse is let go, not on every step of a drag
            if self.settings_unsaved && !ctx.input(|i| i.pointer.any_down()) {
                theme::save(&self.settings);
                self.settings_unsaved = false;
            }
            return;
        }
        self.settings.fix();
        if self.settings.font != self.applied_font {
            theme::apply_font(ctx, &self.settings.font);
            self.applied_font = self.settings.font.clone();
        }
        theme::apply(ctx, &self.settings);
        self.settings_unsaved = true;
        ctx.request_repaint();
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
                        if let Some(w) = width_slider(ui, &mut s.sidebar_width) {
                            // a line where the edge of the sidebar will be
                            let screen = ui.ctx().screen_rect();
                            let x = if s.sidebar_right { screen.right() - w } else { screen.left() + w };
                            ui.ctx()
                                .layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("sidebar_edge")))
                                .vline(x, screen.y_range(), Stroke::new(2.0_f32, theme::accent()));
                        }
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

                section(ui, "Home", |ui| {
                    row(ui, "Songs from Spotify", |ui| {
                        ui.checkbox(&mut s.show_picks, "Show \"Songs we like\" and Spotify's Top 50");
                    });
                });

                section(ui, "Covers and lyrics", |ui| {
                    row(ui, "Find them for me", |ui| {
                        ui.checkbox(&mut s.find_covers, "Look up covers, lyrics and missing song names online");
                    });
                    ui.label(
                        RichText::new(
                            "Sends only a song's title and artist (or its file name) to Deezer, Apple's music search and LRCLIB. \
                             Your music files aren't changed.",
                        )
                        .color(theme::subtle()),
                    );
                });

                section(ui, "Discord", |ui| {
                    row(ui, "Show on Discord", |ui| {
                        ui.checkbox(&mut s.discord, "Show \"Listening to spot\" and your song on your profile");
                    });
                    ui.label(
                        RichText::new(
                            "Nothing to set up: keep the Discord app open on this PC and your profile shows \
                             \"Listening to spot\" with the song you're playing.",
                        )
                        .color(theme::subtle()),
                    );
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
                ui.label(RichText::new(concat!("spot ", env!("CARGO_PKG_VERSION"))).color(theme::subtle()));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Holds the mouse still on a sidebar width slider that sits next to the
    /// sidebar. Returns the width on every frame of the drag, then after letting go.
    fn hold_still(slider: fn(&mut Ui, &mut f32)) -> (Vec<f32>, f32) {
        let ctx = egui::Context::default();
        let mut width = 250.0_f32;
        let mut at = Pos2::ZERO;
        let mut frame = |events: Vec<egui::Event>, width: &mut f32| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 700.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::SidePanel::left("side").resizable(false).exact_width(*width).show(ctx, |_| {});
                egui::CentralPanel::default().show(ctx, |ui| {
                    at = ui.cursor().min;
                    slider(ui, width);
                });
            });
            at
        };
        frame(vec![], &mut width);
        let mouse = frame(vec![], &mut width) + vec2(60.0, 9.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: mouse,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(mouse)], &mut width);
        frame(vec![button(true)], &mut width);
        let mut seen = vec![];
        for _ in 0..8 {
            frame(vec![egui::Event::PointerMoved(mouse)], &mut width);
            seen.push(width);
        }
        frame(vec![button(false)], &mut width);
        frame(vec![], &mut width);
        (seen, width)
    }

    #[test]
    fn chat_tab_follows_its_switch() {
        // settings saved by a version that had the chat
        let mut s = Settings::default();
        s.tabs.retain(|t| t.id != "chat");
        s.tabs.insert(0, theme::TabCfg { id: "chat".into(), shown: true });
        s.fix();
        assert_eq!(s.tabs.iter().any(|t| t.id == "chat"), community::CHAT_ON);
        assert!(s.tabs.iter().any(|t| t.id == "home"));
    }

    #[test]
    fn width_slider_stays_still() {
        // the old way: the page moves under the mouse, so the width keeps jumping
        let (old, _) = hold_still(|ui, w| {
            ui.add(egui::Slider::new(w, 190.0..=400.0).show_value(false));
        });
        println!("old way: {old:?}");
        assert!(old.windows(2).any(|p| (p[0] - p[1]).abs() > 5.0), "the glitch should show up: {old:?}");

        let (new, end) = hold_still(|ui, w| {
            width_slider(ui, w);
        });
        println!("new way: {new:?}, after letting go: {end}");
        assert!(new.iter().all(|w| *w == 250.0), "moved during the drag: {new:?}");
        assert!(end > 300.0 && end < 340.0, "width wasn't used after letting go: {end}");
    }
}
