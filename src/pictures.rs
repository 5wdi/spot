//! Draws spot straight into picture files, with no window, so changes can be
//! looked at. Only used by tests; the pictures land in target/pictures.

use super::*;
use eframe::egui::{epaint, ColorImage, TextureId};
use std::cell::Cell;

thread_local! {
    /// pretend the song is this far in
    pub static AT: Cell<Option<f32>> = const { Cell::new(None) };
}

#[derive(Default)]
struct Canvas {
    textures: HashMap<TextureId, ColorImage>,
}

impl Canvas {
    fn take(&mut self, delta: &epaint::textures::TexturesDelta) {
        for (id, d) in &delta.set {
            let new = match &d.image {
                epaint::ImageData::Color(c) => (**c).clone(),
                epaint::ImageData::Font(f) => ColorImage { size: f.size, pixels: f.srgba_pixels(None).collect() },
            };
            match (d.pos, self.textures.get_mut(id)) {
                (Some([x, y]), Some(old)) => {
                    for row in 0..new.size[1] {
                        let at = (y + row) * old.size[0] + x;
                        old.pixels[at..at + new.size[0]].copy_from_slice(&new.pixels[row * new.size[0]..(row + 1) * new.size[0]]);
                    }
                }
                _ => {
                    self.textures.insert(*id, new);
                }
            }
        }
    }

    fn draw(&self, parts: &[egui::ClippedPrimitive], w: usize, h: usize) -> Vec<[f32; 3]> {
        let mut out = vec![[0.0_f32; 3]; w * h];
        for part in parts {
            let epaint::Primitive::Mesh(m) = &part.primitive else { continue };
            let Some(tex) = self.textures.get(&m.texture_id) else { continue };
            let clip = part.clip_rect;
            for t in m.indices.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize]);
                let area = (b.pos - a.pos).x * (c.pos - a.pos).y - (b.pos - a.pos).y * (c.pos - a.pos).x;
                if area.abs() < 1e-6 {
                    continue;
                }
                let x0 = a.pos.x.min(b.pos.x).min(c.pos.x).max(clip.left()).max(0.0) as usize;
                let y0 = a.pos.y.min(b.pos.y).min(c.pos.y).max(clip.top()).max(0.0) as usize;
                let x1 = (a.pos.x.max(b.pos.x).max(c.pos.x).min(clip.right()).max(0.0).ceil() as usize).min(w);
                let y1 = (a.pos.y.max(b.pos.y).max(c.pos.y).min(clip.bottom()).max(0.0).ceil() as usize).min(h);
                for y in y0..y1 {
                    for x in x0..x1 {
                        let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
                        if !clip.contains(p) {
                            continue;
                        }
                        let side = |u: Pos2, v: Pos2| ((v - u).x * (p - u).y - (v - u).y * (p - u).x) / area;
                        let (k0, k1, k2) = (side(b.pos, c.pos), side(c.pos, a.pos), side(a.pos, b.pos));
                        // the second half of "or" keeps shared edges from being drawn twice
                        let inside = |k: f32, u: Pos2, v: Pos2| k > 0.0 || (k == 0.0 && (u.y, u.x) < (v.y, v.x));
                        if !(inside(k0, b.pos, c.pos) && inside(k1, c.pos, a.pos) && inside(k2, a.pos, b.pos)) {
                            continue;
                        }
                        let uv = (a.uv.to_vec2() * k0 + b.uv.to_vec2() * k1 + c.uv.to_vec2() * k2).to_pos2();
                        let tx = sample(tex, uv);
                        let mix = |i: usize| (a.color[i] as f32 * k0 + b.color[i] as f32 * k1 + c.color[i] as f32 * k2) / 255.0;
                        let alpha = mix(3) * tx[3];
                        let o = &mut out[y * w + x];
                        for (i, v) in o.iter_mut().enumerate() {
                            *v = mix(i) * tx[i] + *v * (1.0 - alpha);
                        }
                    }
                }
            }
        }
        out
    }
}

fn sample(t: &ColorImage, uv: Pos2) -> [f32; 4] {
    let [w, h] = t.size;
    let x = (uv.x * w as f32 - 0.5).clamp(0.0, w as f32 - 1.0);
    let y = (uv.y * h as f32 - 0.5).clamp(0.0, h as f32 - 1.0);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |x: usize, y: usize, i: usize| t.pixels[y * w + x][i] as f32 / 255.0;
    std::array::from_fn(|i| {
        (px(x0, y0, i) * (1.0 - fx) + px(x1, y0, i) * fx) * (1.0 - fy) + (px(x0, y1, i) * (1.0 - fx) + px(x1, y1, i) * fx) * fy
    })
}

/// A window that exists only in memory.
struct Window {
    ctx: egui::Context,
    app: SpotApp,
    canvas: Canvas,
    size: egui::Vec2,
    time: f64,
}

impl Window {
    /// Draws this many frames and returns the last one.
    fn frames(&mut self, n: usize, events: Vec<egui::Event>) -> Vec<egui::ClippedPrimitive> {
        let mut last = vec![];
        let mut events = Some(events);
        for _ in 0..n {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events: events.take().unwrap_or_default(),
                ..Default::default()
            };
            let app = &mut self.app;
            let out = self.ctx.clone().run(input, |ctx| app.draw(ctx));
            self.canvas.take(&out.textures_delta);
            last = self.ctx.tessellate(out.shapes, 1.0);
            std::thread::sleep(Duration::from_millis(4)); // covers and words load in the background
        }
        last
    }

    fn click(&mut self, at: Pos2) {
        self.frames(2, vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.frames(1, vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
        self.frames(1, vec![egui::Event::PointerGone]);
    }

    fn save(&mut self, name: &str) {
        self.frames(40, vec![]);
        self.shot(name);
    }

    /// The very next frame, without waiting for things to stop moving.
    fn shot(&mut self, name: &str) {
        let parts = self.frames(1, vec![]);
        let (w, h) = (self.size.x as usize, self.size.y as usize);
        let bytes: Vec<u8> = self.canvas.draw(&parts, w, h).iter().flatten().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        let dir = Path::new("target").join("pictures");
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::from_raw(w as u32, h as u32, bytes).unwrap().save(dir.join(format!("{name}.png"))).unwrap();
    }
}

/// A made-up cover: soft shapes in a few colors.
fn cover(dir: &Path, n: u32) -> String {
    let colors = [[[240, 90, 60], [60, 30, 120], [250, 190, 80]], [[30, 160, 190], [20, 30, 70], [240, 120, 180]], [[245, 245, 245], [200, 210, 220], [240, 200, 60]]][n as usize % 3];
    let img = image::RgbImage::from_fn(300, 300, |x, y| {
        let (x, y) = (x as f32, y as f32);
        let c = if (x - 200.0).hypot(y - 100.0) < 60.0 { colors[2] } else if y > 170.0 + 30.0 * (x / 40.0).sin() { colors[1] } else { colors[0] };
        image::Rgb(c)
    });
    let f = dir.join(format!("cover{n}.png"));
    img.save(&f).unwrap();
    format!("file://{}", f.display())
}

#[test]
fn songs_and_lyrics_are_open_together() {
    // everything in a folder of its own, never the real library
    let dir = std::env::temp_dir().join(format!("spot-pictures-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("SPOT_HOME", &dir);

    let ctx = egui::Context::default();
    let mut app = SpotApp::new(&ctx);
    (app.scan_rx, app.watch_rx) = (None, None);
    app.lib.folders.clear();
    app.settings = theme::Settings { find_covers: false, discord: false, ..Default::default() };
    let names = ["Paper Lanterns", "Slow Morning", "Northbound", "Glass Houses", "Second Wind", "A Very Long Song Name That Keeps Going (Extended Version)", "Harbor", "Tin Roof", "Daylight", "Quiet Machines", "Marble", "Low Tide"];
    app.lib.tracks = names
        .iter()
        .enumerate()
        .map(|(i, n)| Track {
            path: dir.join(format!("{i}.mp3")),
            title: n.to_string(),
            artist: ["The Test Band", "Example Singer", "Nobody Real"][i % 3].into(),
            album: format!("Album {}", i % 3),
            track_no: i as u32,
            duration: 180.0,
            added: i as u64,
            cover: Some(cover(&dir, i as u32 % 3)),
            guessed: None,
        })
        .collect();
    // words written for this test
    let words = [
        (12.0, "We hung the paper lanterns high"), (16.0, "Above the little street"), (20.0, "And counted every passing car"), (24.5, "By the tapping of our feet"),
        (29.0, "Nobody told the evening it was time for it to leave, so it stayed"), (35.0, "Stayed until the morning"), (39.0, ""), (52.0, "Hold the light"), (55.0, "A little longer"),
        (58.0, "Hold the light"), (61.0, "A little longer"), (66.0, "Till the windows glow"), (70.0, "And we walk home slow"),
    ];
    let lrc: String = words.iter().map(|(t, w)| format!("[{:02}:{:05.2}]{w}\n", (*t / 60.0) as u32, t % 60.0)).collect();
    std::fs::write(dir.join("0.lrc"), &lrc).unwrap();
    std::fs::write(dir.join("2.lrc"), &lrc).unwrap();
    std::fs::write(dir.join("1.lrc"), words.map(|w| w.1).join("\n")).unwrap();
    app.rebuild();
    app.lib.liked = vec![];
    app.view = View::Songs;
    app.now = Some(dir.join("0.mp3"));
    AT.set(Some(25.0));

    let mut w = Window { ctx, app, canvas: Canvas::default(), size: vec2(1280.0, 800.0), time: 0.0 };
    w.save("1-closed");
    assert!(!w.app.lyrics_shown());

    // the Lyrics button opens them beside the songs
    let button = pos2(1280.0 - 136.0 - 24.0 - 62.0, 800.0 - 50.0);
    w.click(button);
    assert!(w.app.settings.lyrics_open && w.app.view == View::Songs);
    w.save("2-beside-songs");
    assert!(w.app.lyrics.shown_line_is(4));
    AT.set(Some(45.0));
    w.save("3-dots");
    w.app.view = View::Home;
    AT.set(Some(56.0));
    w.save("4-home");

    // other songs: words without times, a bright cover, nothing playing
    w.app.view = View::Songs;
    w.app.now = Some(dir.join("1.mp3"));
    w.save("5-untimed");
    w.app.now = Some(dir.join("2.mp3"));
    AT.set(Some(30.0));
    w.save("6-bright-cover");
    w.app.now = None;
    w.save("7-nothing-playing");
    w.app.now = Some(dir.join("0.mp3"));

    // the smallest window still fits both
    w.size = vec2(960.0, 600.0);
    w.save("8-small-window");
    assert!(w.app.lyrics_shown() && w.app.view == View::Songs);
    w.size = vec2(1280.0, 800.0);
    w.frames(3, vec![]);

    // bigger, back beside the songs, closed
    let panel = w.app.settings.lyrics_width;
    let corner = |dx: f32| pos2(1280.0 - 8.0 - dx, 8.0 + 32.0);
    assert!(panel >= 300.0);
    w.click(corner(70.0));
    assert!(w.app.view == View::Lyrics);
    w.save("9-full-page");
    w.click(corner(70.0));
    assert!(w.app.view == View::Songs && w.app.lyrics_shown());
    w.app.settings.sidebar_right = true;
    w.app.settings.colors = theme::PRESETS.last().unwrap().1;
    w.save("10-light-swapped");
    w.app.settings.sidebar_right = false;
    w.app.settings.colors = theme::PRESETS[0].1;
    w.frames(3, vec![]);
    w.click(button);
    assert!(!w.app.lyrics_shown() && w.app.view == View::Songs);

    // a window too small for both opens the page instead, and closes it again
    w.size = vec2(760.0, 600.0);
    w.frames(3, vec![]);
    w.app.toggle_lyrics();
    assert!(w.app.view == View::Lyrics);
    w.save("11-tiny-window");
    w.app.toggle_lyrics();
    assert!(w.app.view == View::Songs);
    w.size = vec2(1280.0, 800.0);
    w.frames(3, vec![]);

    // clicking an album: its cover flies to the new page while that fades in
    w.app.lib.playlists.push(Playlist { name: "Road trip".into(), tracks: (0..5).map(|i| dir.join(format!("{i}.mp3"))).collect() });
    w.app.lib.liked = vec![dir.join("2.mp3"), dir.join("0.mp3")];
    w.app.view = View::Home;
    w.save("12-home-wide");
    w.frames(6, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -420.0), modifiers: Default::default() }, egui::Event::PointerMoved(pos2(600.0, 400.0))]);
    w.save("13-home-scrolled");
    let album = pos2(385.0, 500.0);
    w.click(album);
    assert!(matches!(w.app.view, View::Album(_)), "{:?}", w.app.view);
    w.frames(1, vec![]);
    w.shot("14-album-opening");
    w.save("15-album-open");
    w.app.view = View::Playlist(0);
    w.save("16-playlist");

    // the search box is on every page, and typing in it goes to the results
    w.click(pos2(560.0, 44.0));
    assert!(w.app.view == View::Search);
    w.frames(2, vec![egui::Event::Text("album 1".into())]);
    w.save("17-search");
    assert_eq!(w.app.search, "album 1");
    w.app.search.clear();

    // settings, then the Christmas theme
    w.app.view = View::Settings;
    w.save("18-settings");
    w.app.settings.christmas = true;
    w.save("19-christmas-settings");
    w.app.view = View::Home;
    w.save("20-christmas-home");
    w.app.view = View::Songs;
    w.app.settings.lyrics_open = true;
    w.save("21-christmas-songs");
    w.app.settings.sort = 1;
    w.app.rebuild();
    assert_eq!(w.app.lib.tracks[w.app.sorted[0]].title, "A Very Long Song Name That Keeps Going (Extended Version)");
    w.app.settings.christmas = false;
    w.app.settings_tab = 4;
    w.app.view = View::Settings;
    w.save("22-more-settings");

    // how long one frame takes to lay out, snow and all (no graphics card here)
    w.app.settings.christmas = true;
    w.app.view = View::Home;
    w.frames(20, vec![]);
    let start = Instant::now();
    for _ in 0..200 {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, w.size)), ..Default::default() };
        let app = &mut w.app;
        let out = w.ctx.clone().run(input, |ctx| app.draw(ctx));
        let _ = w.ctx.tessellate(out.shapes, 1.0);
    }
    let each = start.elapsed().as_secs_f32() * 1000.0 / 200.0;
    println!("one Christmas frame: {each:.2} ms");
    assert!(each < 8.0, "too slow to be smooth: {each} ms");
    AT.set(None);
}
