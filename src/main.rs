#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod encode;
mod i18n;
mod logic;
mod render;
mod session;

use capture::{list_windows, start_recording, RecordHandle, Target, WindowInfo};
use eframe::egui;
use i18n::{texts, Lang};
use render::Background;
use session::{default_output_dir, export_mp4, timestamped_name, ExportOptions};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const VERSION_LABEL: &str = "0.1.0-test1";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("Sorot {VERSION_LABEL}");
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--render-demo") {
        let out = args
            .get(pos + 1)
            .cloned()
            .unwrap_or_else(|| "sorot-demo.mp4".to_string());
        let log_path = PathBuf::from(&out).with_extension("log");
        match render_demo(&PathBuf::from(&out)) {
            Ok(()) => {
                let _ = std::fs::write(&log_path, format!("demo ok: {out}\n"));
                println!("demo ok: {out}");
            }
            Err(e) => {
                let _ = std::fs::write(&log_path, format!("demo gagal: {e}\n"));
                eprintln!("demo gagal: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    capture::enable_dpi_awareness();
    // Jalur gambar utama yang ringan; bila tidak tersedia di mesin ini,
    // coba jalur cadangan supaya aplikasi tetap terbuka.
    for renderer in [eframe::Renderer::Glow, eframe::Renderer::Wgpu] {
        encode::debug_log(&format!("app: mencoba jalur gambar {renderer:?}"));
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Sorot")
                .with_inner_size([880.0, 660.0])
                .with_min_inner_size([420.0, 300.0])
                .with_icon(make_icon()),
            renderer,
            follow_system_theme: false,
            default_theme: egui::Theme::Dark,
            ..Default::default()
        };
        let result = eframe::run_native(
            "Sorot",
            options,
            Box::new(|cc| {
                encode::debug_log("app: jendela dibuat");
                setup_style(&cc.egui_ctx);
                Ok(Box::new(App::default()))
            }),
        );
        match result {
            Ok(()) => {
                encode::debug_log("app: selesai normal");
                return;
            }
            Err(e) => encode::debug_log(&format!("app: jalur gambar gagal: {e}")),
        }
    }
    std::process::exit(1);
}

/// Ikon buatan sendiri: lingkaran fokus teal di atas kotak gelap membulat.
fn make_icon() -> egui::IconData {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            // Kotak membulat: jarak ke tepi.
            let qx = dx.abs() - (center - 10.0);
            let qy = dy.abs() - (center - 10.0);
            let box_d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt()
                + qx.max(qy).min(0.0)
                - 10.0;
            if box_d > 0.0 {
                continue;
            }
            let (mut r, mut g, mut b) = (26u8, 28u8, 38u8);
            if (dist - 17.0).abs() < 3.4 {
                (r, g, b) = (45, 212, 191);
            } else if dist < 6.0 {
                (r, g, b) = (248, 113, 113);
            }
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = 255;
        }
    }
    egui::IconData { rgba, width: size, height: size }
}

fn setup_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::from_rgb(22, 24, 33);
    visuals.window_fill = egui::Color32::from_rgb(22, 24, 33);
    visuals.extreme_bg_color = egui::Color32::from_rgb(16, 18, 26);
    visuals.widgets.noninteractive.bg_fill = egui::Color32::from_rgb(30, 33, 46);
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(38, 42, 58);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(50, 56, 76);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(45, 212, 191);
    visuals.selection.bg_fill = egui::Color32::from_rgb(20, 120, 110);
    visuals.hyperlink_color = egui::Color32::from_rgb(45, 212, 191);
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 10.0);
        style.spacing.button_padding = egui::vec2(16.0, 9.0);
        for (text_style, size) in [
            (egui::TextStyle::Heading, 30.0),
            (egui::TextStyle::Body, 16.0),
            (egui::TextStyle::Button, 16.0),
            (egui::TextStyle::Small, 13.0),
        ] {
            style.text_styles.insert(
                text_style,
                egui::FontId::new(size, egui::FontFamily::Proportional),
            );
        }
    });
}

enum Phase {
    Idle,
    Countdown(Instant),
    Recording(RecordHandle),
    Rendering {
        progress: Arc<Mutex<f32>>,
        rx: mpsc::Receiver<Result<PathBuf, String>>,
    },
    Done(PathBuf),
    Failed(String),
}

struct App {
    lang: Lang,
    phase: Phase,
    record_window: bool,
    windows: Vec<WindowInfo>,
    selected_window: Option<isize>,
    background: Background,
    zoom_choice: usize, // 0 mati, 1 lembut, 2 kuat
    hint: Option<String>,
    shrunk: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            lang: Lang::Id,
            phase: Phase::Idle,
            record_window: false,
            windows: list_windows(),
            selected_window: None,
            background: Background::Dusk,
            zoom_choice: 1,
            hint: None,
            shrunk: false,
        }
    }
}

impl App {
    fn max_zoom(&self) -> f32 {
        match self.zoom_choice {
            0 => 1.0,
            2 => 1.9,
            _ => 1.55,
        }
    }

    fn begin_countdown(&mut self) {
        let t = texts(self.lang);
        if self.record_window && self.selected_window.is_none() {
            self.hint = Some(t.pick_window_first.to_string());
            return;
        }
        self.hint = None;
        self.phase = Phase::Countdown(Instant::now() + Duration::from_millis(3000));
    }

    fn start_now(&mut self, ctx: &egui::Context) {
        let target = if self.record_window {
            Target::Window(self.selected_window.unwrap_or(0))
        } else {
            Target::FullScreen
        };
        match start_recording(target) {
            Ok(handle) => {
                self.phase = Phase::Recording(handle);
                // Kecilkan jendela jadi bilah berhenti yang selalu di atas.
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(430.0, 170.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                    egui::WindowLevel::AlwaysOnTop,
                ));
                self.shrunk = true;
            }
            Err(e) => self.phase = Phase::Failed(e),
        }
    }

    fn stop_and_render(&mut self, ctx: &egui::Context) {
        let phase = std::mem::replace(&mut self.phase, Phase::Idle);
        if let Phase::Recording(handle) = phase {
            if self.shrunk {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(880.0, 660.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                    egui::WindowLevel::Normal,
                ));
                self.shrunk = false;
            }
            let progress = Arc::new(Mutex::new(0.0f32));
            let progress_thread = progress.clone();
            let (tx, rx) = mpsc::channel();
            let opts = ExportOptions {
                background: self.background,
                max_zoom: self.max_zoom(),
            };
            std::thread::spawn(move || {
                let result = (|| -> Result<PathBuf, String> {
                    let session = handle.finish()?;
                    let out = default_output_dir().join(timestamped_name());
                    let cancel = Arc::new(AtomicBool::new(false));
                    let done = export_mp4(
                        &session,
                        &out,
                        &opts,
                        &|p| {
                            if let Ok(mut v) = progress_thread.lock() {
                                *v = p;
                            }
                        },
                        &cancel,
                    );
                    let _ = std::fs::remove_dir_all(&session.dir);
                    done
                })();
                let _ = tx.send(result);
            });
            self.phase = Phase::Rendering { progress, rx };
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let t = texts(self.lang);

        // Peralihan fase yang bergantung waktu.
        match &self.phase {
            Phase::Countdown(until) => {
                ctx.request_repaint_after(Duration::from_millis(50));
                if Instant::now() >= *until {
                    self.start_now(ctx);
                }
            }
            Phase::Recording(handle) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                if handle.is_finished() {
                    // Berhenti lewat F9.
                    self.stop_and_render(ctx);
                }
            }
            Phase::Rendering { rx, .. } => {
                ctx.request_repaint_after(Duration::from_millis(100));
                if let Ok(result) = rx.try_recv() {
                    self.phase = match result {
                        Ok(path) => Phase::Done(path),
                        Err(e) => Phase::Failed(e),
                    };
                }
            }
            _ => {}
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            match &self.phase {
                Phase::Recording(handle) => {
                    let elapsed = handle.elapsed().as_secs();
                    ui.vertical_centered(|ui| {
                        ui.add_space(14.0);
                        let pulse = (ctx.input(|i| i.time) * 2.0).sin() * 0.5 + 0.5;
                        let red = egui::Color32::from_rgb(
                            200 + (55.0 * pulse) as u8,
                            60,
                            60,
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{}  {:02}:{:02}",
                                t.recording,
                                elapsed / 60,
                                elapsed % 60
                            ))
                            .size(22.0)
                            .color(red)
                            .strong(),
                        );
                        ui.add_space(8.0);
                        let stop = egui::Button::new(
                            egui::RichText::new(t.stop).size(20.0).strong().color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(200, 50, 50))
                        .min_size(egui::vec2(220.0, 52.0));
                        if ui.add(stop).clicked() {
                            self.stop_and_render(ctx);
                        }
                        ui.label(egui::RichText::new(t.stop_hint).small().weak());
                    });
                }
                Phase::Countdown(until) => {
                    let remain = until.saturating_duration_since(Instant::now()).as_secs_f32();
                    let number = remain.ceil().max(1.0) as u32;
                    ui.vertical_centered(|ui| {
                        ui.add_space(120.0);
                        ui.label(egui::RichText::new(t.starting_in).size(22.0).weak());
                        ui.label(
                            egui::RichText::new(number.to_string())
                                .size(110.0)
                                .strong()
                                .color(egui::Color32::from_rgb(45, 212, 191)),
                        );
                    });
                }
                Phase::Rendering { progress, .. } => {
                    let p = progress.lock().map(|v| *v).unwrap_or(0.0);
                    ui.vertical_centered(|ui| {
                        ui.add_space(150.0);
                        ui.label(egui::RichText::new(t.making_video).size(24.0).strong());
                        ui.add_space(16.0);
                        ui.add(
                            egui::ProgressBar::new(p)
                                .desired_width(420.0)
                                .show_percentage(),
                        );
                    });
                }
                Phase::Done(path) => {
                    let path = path.clone();
                    ui.vertical_centered(|ui| {
                        ui.add_space(110.0);
                        ui.label(
                            egui::RichText::new(t.done_title)
                                .size(32.0)
                                .strong()
                                .color(egui::Color32::from_rgb(45, 212, 191)),
                        );
                        ui.add_space(10.0);
                        ui.label(format!("{}:", t.saved_to));
                        ui.label(egui::RichText::new(path.display().to_string()).small());
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            let total = 360.0;
                            ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                            if ui
                                .add(
                                    egui::Button::new(t.open_folder)
                                        .min_size(egui::vec2(170.0, 46.0)),
                                )
                                .clicked()
                            {
                                open_folder(&path);
                            }
                            if ui
                                .add(
                                    egui::Button::new(t.record_again)
                                        .min_size(egui::vec2(170.0, 46.0)),
                                )
                                .clicked()
                            {
                                self.windows = list_windows();
                                self.phase = Phase::Idle;
                            }
                        });
                    });
                }
                Phase::Failed(msg) => {
                    let msg = msg.clone();
                    ui.vertical_centered(|ui| {
                        ui.add_space(130.0);
                        ui.label(
                            egui::RichText::new(t.failed)
                                .size(30.0)
                                .strong()
                                .color(egui::Color32::from_rgb(248, 113, 113)),
                        );
                        ui.add_space(8.0);
                        ui.label(&msg);
                        ui.add_space(16.0);
                        if ui
                            .add(egui::Button::new(t.try_again).min_size(egui::vec2(180.0, 46.0)))
                            .clicked()
                        {
                            self.windows = list_windows();
                            self.phase = Phase::Idle;
                        }
                    });
                }
                Phase::Idle => {
                    self.idle_ui(ui, ctx);
                }
            }
        });
    }
}

impl App {
    fn idle_ui(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let t = texts(self.lang);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Sorot")
                            .size(40.0)
                            .strong()
                            .color(egui::Color32::from_rgb(45, 212, 191)),
                    );
                    ui.label(egui::RichText::new(t.tagline).weak());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if ui.selectable_label(self.lang == Lang::En, "EN").clicked() {
                        self.lang = Lang::En;
                    }
                    if ui.selectable_label(self.lang == Lang::Id, "ID").clicked() {
                        self.lang = Lang::Id;
                    }
                    ui.label(egui::RichText::new(t.language).weak());
                });
            });
            ui.add_space(14.0);

            section(ui, t.what_to_record, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(!self.record_window, t.full_screen)
                        .clicked()
                    {
                        self.record_window = false;
                    }
                    if ui.selectable_label(self.record_window, t.window).clicked() {
                        self.record_window = true;
                        self.windows = list_windows();
                    }
                });
                if self.record_window {
                    ui.add_space(6.0);
                    if self.windows.is_empty() {
                        ui.label(egui::RichText::new(t.no_windows).weak());
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("window-list")
                            .max_height(150.0)
                            .show(ui, |ui| {
                                for w in &self.windows {
                                    let label = format!(
                                        "{}  ({}×{})",
                                        truncate(&w.title, 64),
                                        w.width,
                                        w.height
                                    );
                                    if ui
                                        .selectable_label(
                                            self.selected_window == Some(w.handle),
                                            label,
                                        )
                                        .clicked()
                                    {
                                        self.selected_window = Some(w.handle);
                                        self.hint = None;
                                    }
                                }
                            });
                    }
                    if ui.small_button(t.refresh).clicked() {
                        self.windows = list_windows();
                    }
                }
            });

            section(ui, t.background, |ui| {
                ui.horizontal(|ui| {
                    for (bg, label) in [
                        (Background::Dusk, t.bg_dusk),
                        (Background::Dark, t.bg_dark),
                        (Background::Light, t.bg_light),
                    ] {
                        if ui.selectable_label(self.background == bg, label).clicked() {
                            self.background = bg;
                        }
                    }
                });
            });

            section(ui, t.zoom_strength, |ui| {
                ui.horizontal(|ui| {
                    for (idx, label) in [(0usize, t.zoom_off), (1, t.zoom_soft), (2, t.zoom_strong)]
                    {
                        if ui.selectable_label(self.zoom_choice == idx, label).clicked() {
                            self.zoom_choice = idx;
                        }
                    }
                });
            });

            if let Some(hint) = &self.hint {
                ui.label(
                    egui::RichText::new(hint)
                        .color(egui::Color32::from_rgb(251, 191, 36)),
                );
            }

            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                let start = egui::Button::new(
                    egui::RichText::new(t.start.to_string())
                        .size(21.0)
                        .strong()
                        .color(egui::Color32::from_rgb(10, 30, 28)),
                )
                .fill(egui::Color32::from_rgb(45, 212, 191))
                .min_size(egui::vec2(320.0, 58.0));
                if ui.add(start).clicked() {
                    self.begin_countdown();
                }
                ui.add_space(14.0);
                ui.label(egui::RichText::new(t.about).small().weak());
            });
        });
    }
}

fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(egui::Color32::from_rgb(30, 33, 46))
        .rounding(egui::Rounding::same(14))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(title).strong().size(17.0));
            ui.add_space(6.0);
            body(ui);
        });
    ui.add_space(12.0);
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{cut}…")
    }
}

fn open_folder(file: &PathBuf) {
    let dir = file.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| file.clone());
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
    }
}

/// Video contoh buatan sendiri untuk membuktikan jalur render + penulisan MP4.
fn render_demo(out: &PathBuf) -> Result<(), String> {
    use logic::{ClickEvent, CursorSample};
    use session::{FrameRef, Session};

    let dir = std::env::temp_dir().join(format!(
        "sorot-demo-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (w, h) = (1280u32, 720u32);
    let total = 90u64; // 3 detik pada 30 fps
    let mut frames = Vec::new();
    let mut cursor = Vec::new();
    for i in 0..total {
        let t_ms = i * 1000 / 30;
        let f = i as f32 / total as f32;
        let cx = 200.0 + f * 880.0;
        let cy = 360.0 + (f * std::f32::consts::TAU).sin() * 140.0;
        let mut img = image::RgbImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let r = (x * 255 / w) as u8;
                let g = (y * 255 / h) as u8;
                img.put_pixel(x, y, image::Rgb([r, g, 170]));
            }
        }
        // Kotak putih mengikuti titik kursor contoh.
        for y in (cy as i32 - 26).max(0)..(cy as i32 + 26).min(h as i32) {
            for x in (cx as i32 - 26).max(0)..(cx as i32 + 26).min(w as i32) {
                img.put_pixel(x as u32, y as u32, image::Rgb([255, 255, 255]));
            }
        }
        let file = format!("frame-{i:06}.jpg");
        img.save(dir.join(&file)).map_err(|e| e.to_string())?;
        frames.push(FrameRef { t_ms, file });
        cursor.push(CursorSample { t_ms, x: cx, y: cy });
    }
    encode::debug_log("demo: frame contoh selesai");
    let session = Session {
        dir: dir.clone(),
        width: w,
        height: h,
        frames,
        cursor,
        clicks: vec![ClickEvent { t_ms: 1500, x: 640.0, y: 360.0 }],
        duration_ms: 3000,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let _ = cancel.load(Ordering::Relaxed);
    encode::debug_log("demo: mulai export");
    let result = export_mp4(
        &session,
        out,
        &ExportOptions { background: Background::Dusk, max_zoom: 1.55 },
        &|_| {},
        &cancel,
    );
    let _ = std::fs::remove_dir_all(&dir);
    result.map(|_| ())
}
