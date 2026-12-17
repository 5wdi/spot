//! Community tab (everyone), upload form, and the owner-only Accept songs tab.

use super::*;
use community::Song;

pub struct Upload {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub rights: bool,
    pub sending: bool,
}

pub enum CMsg {
    List(bool, Result<Vec<Song>, String>),
    Fetched(PathBuf, Result<PathBuf, String>),
    Uploaded(Result<(), String>),
    Moderated(Song, bool, Result<(), String>),
    AdminChecked(String, Result<(), String>),
}

impl SpotApp {
    fn cspawn(&self, job: impl FnOnce() -> CMsg + Send + 'static) {
        let tx = self.net_tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    /// Song info for a community song (before or after it's downloaded).
    pub(crate) fn cloud_info(&self, p: &PathBuf) -> Option<Track> {
        if let Some(t) = self.cloud_tracks.get(p) {
            return Some(t.clone());
        }
        self.cloud.get(p).map(|s| Track {
            path: p.clone(),
            title: s.title.clone(),
            artist: s.artist.clone(),
            album: "Community".into(),
            track_no: 0,
            duration: 0.0,
            added: 0,
            cover: None,
            guessed: None,
        })
    }

    /// Starts downloading a community song if it isn't on this PC yet.
    /// Returns true when the caller has to wait for it.
    pub(crate) fn ensure_cloud(&mut self, path: &PathBuf) -> bool {
        if path.exists() {
            return false;
        }
        let Some(song) = self.cloud.get(path).cloned() else {
            return false;
        };
        if self.fetching.insert(path.clone()) {
            let admin = self.admin.clone();
            let p = path.clone();
            self.cspawn(move || CMsg::Fetched(p, community::fetch(&song, admin.as_deref())));
        }
        true
    }

    pub(crate) fn poll_cloud(&mut self) {
        while let Ok(m) = self.net_rx.try_recv() {
            match m {
                CMsg::List(pending, r) => {
                    if pending {
                        self.pend_loading = false;
                        self.pend = Some(r);
                    } else {
                        self.comm_loading = false;
                        self.comm = Some(r);
                    }
                }
                CMsg::Fetched(path, r) => {
                    self.fetching.remove(&path);
                    match r {
                        Ok(file) => {
                            if let Some(s) = self.cloud.get(&path) {
                                let mut t = read_track(&file);
                                t.title = s.title.clone();
                                t.artist = s.artist.clone();
                                t.album = "Community".into();
                                self.cloud_tracks.insert(path.clone(), t);
                            }
                            if self.loading.as_ref() == Some(&path) && self.now.as_ref() == Some(&path) {
                                self.loading = None;
                                self.play_current();
                            }
                        }
                        Err(e) => {
                            if self.loading.as_ref() == Some(&path) {
                                self.loading = None;
                            }
                            self.toast(format!("Couldn't load the song: {}", e));
                        }
                    }
                }
                CMsg::Uploaded(r) => match r {
                    Ok(()) => {
                        self.up = None;
                        self.toast("Sent! It shows up in Community once it's accepted.");
                        if self.admin.is_some() {
                            self.pend = None;
                        }
                    }
                    Err(e) => {
                        if let Some(u) = &mut self.up {
                            u.sending = false;
                        }
                        self.toast(format!("Upload failed: {}", e));
                    }
                },
                CMsg::Moderated(song, accepted, r) => {
                    self.busy.remove(&song.id);
                    match r {
                        Ok(()) => {
                            for list in [&mut self.pend, &mut self.comm].into_iter().flatten().flatten() {
                                list.retain(|s| s.id != song.id);
                            }
                            if accepted {
                                self.comm = None;
                                self.toast(format!("Accepted \u{201c}{}\u{201d}. Everyone can hear it now.", song.title));
                            } else {
                                self.toast(format!("Removed \u{201c}{}\u{201d}", song.title));
                            }
                        }
                        Err(e) => self.toast(format!("Couldn't do that: {}", e)),
                    }
                }
                CMsg::AdminChecked(key, r) => {
                    self.admin_checking = false;
                    match r {
                        Ok(()) => {
                            community::save_admin(&key);
                            self.admin = Some(key);
                            self.admin_open = false;
                            self.admin_input.clear();
                            self.pend = None;
                            self.toast("Owner key saved. Right-click a chat message to delete it or block someone.");
                            self.apply(Action::Go(View::Chat));
                        }
                        Err(e) => self.toast(format!("That key didn't work: {}", e)),
                    }
                }
            }
        }
    }

    pub(crate) fn apply_cloud(&mut self, a: Action) {
        match a {
            Action::CommRefresh => {
                if community::SONGS_ON && !self.comm_loading {
                    self.comm_loading = true;
                    self.cspawn(|| CMsg::List(false, community::list(false, None)));
                }
            }
            Action::PendRefresh => {
                if let Some(key) = self.admin.clone() {
                    if !self.pend_loading {
                        self.pend_loading = true;
                        self.cspawn(move || CMsg::List(true, community::list(true, Some(&key))));
                    }
                }
            }
            Action::PlayCloud { pending, start } => {
                let list = if pending { &self.pend } else { &self.comm };
                let Some(Ok(songs)) = list else { return };
                let songs = songs.clone();
                let mut paths = vec![];
                for s in songs {
                    let p = s.local_path();
                    self.cloud.insert(p.clone(), s);
                    paths.push(p);
                }
                let src = if pending { View::Accept } else { View::Community };
                self.start_queue_paths(paths, start, Some(src));
            }
            Action::UploadPick => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Pick a song to upload")
                    .add_filter("Music", community::EXTS)
                    .pick_file()
                {
                    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    if size > community::MAX_BYTES {
                        self.toast("That file is too big. Songs can be up to 25 MB.");
                        return;
                    }
                    let t = read_track(&path);
                    let artist = if t.artist == "Unknown artist" { String::new() } else { t.artist };
                    self.up = Some(Upload { path, title: t.title, artist, rights: false, sending: false });
                }
            }
            Action::UploadSend => {
                if let Some(u) = &mut self.up {
                    if u.sending || !u.rights || u.title.trim().is_empty() || u.artist.trim().is_empty() {
                        return;
                    }
                    u.sending = true;
                    let (p, t, ar) = (u.path.clone(), u.title.trim().to_string(), u.artist.trim().to_string());
                    self.cspawn(move || CMsg::Uploaded(community::upload(&p, &t, &ar)));
                }
            }
            Action::UploadCancel => self.up = None,
            Action::Moderate(song, accept) => {
                let Some(key) = self.admin.clone() else { return };
                if !self.busy.insert(song.id.clone()) {
                    return;
                }
                self.cspawn(move || {
                    let r = if accept { community::approve(&song, &key) } else { community::remove(&song, &key) };
                    CMsg::Moderated(song, accept, r)
                });
            }
            Action::AdminOpen => {
                if (community::CHAT_ON || community::SONGS_ON) && community::configured() {
                    self.admin_open = true;
                }
            }
            Action::AdminSave => {
                let key = self.admin_input.trim().to_string();
                if key.is_empty() || self.admin_checking {
                    return;
                }
                self.admin_checking = true;
                let k = key.clone();
                self.cspawn(move || CMsg::AdminChecked(k, community::check_admin(&key)));
            }
            Action::AdminForget => {
                community::forget_admin();
                self.admin = None;
                self.pend = None;
                if self.view == View::Accept {
                    self.view = View::Community;
                }
                self.toast("Owner key removed from this PC");
            }
            _ => {}
        }
    }

    /// The hidden owner-key box (Ctrl+Shift+A).
    pub(crate) fn ui_admin_window(&mut self, ctx: &egui::Context, acts: &mut Vec<Action>) {
        if !self.admin_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Owner key")
            .collapsible(false)
            .resizable(false)
            .fixed_size(vec2(440.0, 0.0))
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Paste your Supabase secret key (Project Settings → API Keys → Secret keys). \
                         It's saved only on this PC and lets you delete chat messages and block people. \
                         Never put it anywhere else.",
                    )
                    .color(theme::subtle()),
                );
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(theme::field())
                    .stroke(Stroke::new(1.0_f32, theme::faint()))
                    .rounding(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.admin_input)
                                .password(true)
                                .hint_text("sb_secret_…")
                                .frame(false)
                                .desired_width(f32::INFINITY),
                        );
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let label = if self.admin_checking { "Checking…" } else { "Save key" };
                    let b = egui::Button::new(RichText::new(label).color(theme::on_accent()).strong()).fill(theme::accent());
                    if ui.add_enabled(!self.admin_checking, b).clicked() {
                        acts.push(Action::AdminSave);
                    }
                    if self.admin.is_some() && ui.button("Remove key from this PC").clicked() {
                        acts.push(Action::AdminForget);
                        self.admin_open = false;
                    }
                });
            });
        if !open {
            self.admin_open = false;
            self.admin_input.clear();
        }
    }

    fn page_header(&self, ui: &mut Ui, title: &str, text: &str) {
        ui.add_space(8.0);
        ui.label(RichText::new(title).font(bold(34.0)).color(theme::text()));
        ui.add_space(4.0);
        ui.label(RichText::new(text).color(theme::subtle()).size(15.0));
        ui.add_space(14.0);
    }

    fn not_connected(ui: &mut Ui) {
        egui::Frame::none().fill(theme::card()).rounding(theme::rounding()).inner_margin(18.0).show(ui, |ui| {
            ui.label(RichText::new("Community isn't connected to a server yet.").font(bold(17.0)).color(theme::text()));
            ui.add_space(4.0);
            ui.label(RichText::new("The owner of this spot still has to set up the song server.").color(theme::subtle()));
        });
    }

    /// One song row. Returns true if the row itself was clicked.
    fn cloud_row(&self, ui: &mut Ui, n: usize, song: &Song, extra_w: f32) -> (Rect, bool) {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let p = ui.painter().clone();
        let path = song.local_path();
        let current = self.now.as_ref() == Some(&path);
        if resp.hovered() || current {
            p.rect_filled(rect, 6.0, theme::row_hover());
        }
        let nc = pos2(rect.left() + 24.0, rect.center().y);
        if self.loading.as_ref() == Some(&path) {
            p.text(nc, Align2::CENTER_CENTER, "…", bold(16.0), theme::accent());
        } else if current && self.is_playing() {
            paint_icon(&p, nc, 12.0, Icon::Pause, theme::accent());
        } else if resp.hovered() {
            paint_icon(&p, nc, 12.0, Icon::Play, theme::text());
        } else {
            p.text(nc, Align2::CENTER_CENTER, format!("{}", n + 1), FontId::proportional(15.0), theme::subtle());
        }
        let art = Rect::from_min_size(pos2(rect.left() + 48.0, rect.center().y - 21.0), vec2(42.0, 42.0));
        paint_cover(&p, art, &song.title, 4.0);
        let tx = art.right() + 14.0;
        let clip = p.with_clip_rect(Rect::from_min_max(pos2(tx, rect.top()), pos2(rect.right() - extra_w - 12.0, rect.bottom())));
        clip.text(pos2(tx, rect.center().y - 9.0), Align2::LEFT_CENTER, &song.title, FontId::proportional(15.0), if current { theme::accent() } else { theme::text() });
        clip.text(pos2(tx, rect.center().y + 11.0), Align2::LEFT_CENTER, &song.artist, FontId::proportional(13.0), theme::subtle());
        (rect, resp.clicked())
    }

    fn row_click(&self, acts: &mut Vec<Action>, song: &Song, pending: bool, i: usize) {
        if self.now.as_ref() == Some(&song.local_path()) && self.loading.is_none() {
            acts.push(Action::TogglePause);
        } else {
            acts.push(Action::PlayCloud { pending, start: i });
        }
    }

    fn ui_upload_form(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let Some(u) = &mut self.up else { return };
        egui::Frame::none().fill(theme::card()).rounding(theme::rounding()).inner_margin(18.0).show(ui, |ui| {
            ui.set_max_width(560.0);
            ui.label(RichText::new("Upload a song").font(bold(18.0)).color(theme::text()));
            ui.label(RichText::new(u.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).color(theme::subtle()));
            ui.add_space(10.0);
            let field = |ui: &mut Ui, label: &str, val: &mut String| {
                ui.label(RichText::new(label).color(theme::subtle()).size(13.0));
                egui::Frame::none()
                    .fill(theme::field())
                    .stroke(Stroke::new(1.0_f32, theme::faint()))
                    .rounding(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.add(egui::TextEdit::singleline(val).frame(false).desired_width(f32::INFINITY).char_limit(200));
                    });
                ui.add_space(6.0);
            };
            field(ui, "Song title", &mut u.title);
            field(ui, "Artist", &mut u.artist);
            ui.checkbox(&mut u.rights, "I made this song, or I have permission to share it publicly");
            ui.add_space(4.0);
            ui.label(RichText::new("Songs are checked before they go public. Songs copied from Spotify, YouTube or other apps will be rejected.").color(theme::faint()).size(12.0));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let ok = u.rights && !u.title.trim().is_empty() && !u.artist.trim().is_empty() && !u.sending;
                let label = if u.sending { "Uploading…" } else { "Send for approval" };
                let b = egui::Button::new(RichText::new(label).color(theme::on_accent()).strong()).fill(theme::accent());
                if ui.add_enabled(ok, b).clicked() {
                    acts.push(Action::UploadSend);
                }
                if !u.sending && ui.button("Cancel").clicked() {
                    acts.push(Action::UploadCancel);
                }
            });
        });
        ui.add_space(16.0);
    }

    pub(crate) fn ui_community(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(24.0, 4.0)).show(ui, |ui| {
                self.page_header(
                    ui,
                    "Community",
                    "Songs shared by spot listeners. Every song is checked before it goes public.",
                );
                if !community::SONGS_ON {
                    Self::not_connected(ui);
                    return;
                }
                if self.comm.is_none() && !self.comm_loading {
                    acts.push(Action::CommRefresh);
                }
                ui.horizontal(|ui| {
                    let b = egui::Button::new(RichText::new("⬆  Upload a song").color(theme::on_accent()).strong())
                        .fill(theme::accent())
                        .min_size(vec2(0.0, 36.0));
                    if ui.add_enabled(self.up.is_none(), b).clicked() {
                        acts.push(Action::UploadPick);
                    }
                    if ui.add(egui::Button::new("⟳  Refresh").min_size(vec2(0.0, 36.0))).clicked() {
                        acts.push(Action::CommRefresh);
                    }
                });
                ui.add_space(16.0);
                self.ui_upload_form(ui, acts);

                match &self.comm {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Loading…").color(theme::subtle()));
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("Couldn't load community songs: {}", e)).color(theme::subtle()));
                    }
                    Some(Ok(songs)) if songs.is_empty() => {
                        ui.label(RichText::new("No songs yet. Be the first to upload one!").color(theme::subtle()).size(15.0));
                    }
                    Some(Ok(songs)) => {
                        let songs = songs.clone();
                        let admin = self.admin.is_some();
                        for (i, s) in songs.iter().enumerate() {
                            let extra = if admin { 100.0 } else { 0.0 };
                            let (rect, clicked) = self.cloud_row(ui, i, s, extra);
                            if admin {
                                let br = Rect::from_center_size(pos2(rect.right() - 54.0, rect.center().y), vec2(88.0, 30.0));
                                let busy = self.busy.contains(&s.id);
                                let r = ui.put(br, egui::Button::new(if busy { "…" } else { "Remove" }));
                                if r.on_hover_text("Owner only: take this song off Community").clicked() && !busy {
                                    acts.push(Action::Moderate(s.clone(), false));
                                }
                            }
                            if clicked {
                                self.row_click(acts, s, false, i);
                            }
                        }
                    }
                }
                ui.add_space(24.0);
            });
        });
    }

    pub(crate) fn ui_accept(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        if self.admin.is_none() {
            self.view = View::Community;
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(24.0, 4.0)).show(ui, |ui| {
                self.page_header(
                    ui,
                    "Accept songs",
                    "Only you can see this tab. Uploaded songs stay private until you accept them. Play one to check it first.",
                );
                if self.pend.is_none() && !self.pend_loading {
                    acts.push(Action::PendRefresh);
                }
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new("⟳  Refresh").min_size(vec2(0.0, 34.0))).clicked() {
                        acts.push(Action::PendRefresh);
                    }
                    if ui.add(egui::Button::new("Owner key…").min_size(vec2(0.0, 34.0))).clicked() {
                        acts.push(Action::AdminOpen);
                    }
                });
                ui.add_space(16.0);
                match &self.pend {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Loading…").color(theme::subtle()));
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("Couldn't load uploads: {}", e)).color(theme::subtle()));
                    }
                    Some(Ok(songs)) if songs.is_empty() => {
                        ui.label(RichText::new("Nothing waiting. New uploads show up here.").color(theme::subtle()).size(15.0));
                    }
                    Some(Ok(songs)) => {
                        let songs = songs.clone();
                        for (i, s) in songs.iter().enumerate() {
                            let (rect, clicked) = self.cloud_row(ui, i, s, 210.0);
                            let busy = self.busy.contains(&s.id);
                            let acc = Rect::from_center_size(pos2(rect.right() - 160.0, rect.center().y), vec2(96.0, 30.0));
                            let rej = Rect::from_center_size(pos2(rect.right() - 54.0, rect.center().y), vec2(88.0, 30.0));
                            let ab = egui::Button::new(RichText::new(if busy { "…" } else { "✔ Accept" }).color(theme::on_accent()).strong()).fill(theme::accent());
                            if ui.put(acc, ab).clicked() && !busy {
                                acts.push(Action::Moderate(s.clone(), true));
                            }
                            if ui.put(rej, egui::Button::new("✖ Reject")).clicked() && !busy {
                                acts.push(Action::Moderate(s.clone(), false));
                            }
                            if clicked {
                                self.row_click(acts, s, true, i);
                            }
                        }
                    }
                }
                ui.add_space(24.0);
            });
        });
    }
}
