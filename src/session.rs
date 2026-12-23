//! Sesi rekaman: frame JPEG sementara + log kursor/klik, lalu render ke MP4.

use crate::encode::Mp4Writer;
use crate::logic::{cursor_at, fit_even, smooth_cursor, zoom_track, ClickEvent, CursorSample};
use crate::render::{compose_frame, layout, to_bgra, Background, FrameInput};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const FPS: u32 = 30;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameRef {
    pub t_ms: u64,
    pub file: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub dir: PathBuf,
    pub width: u32,
    pub height: u32,
    pub frames: Vec<FrameRef>,
    pub cursor: Vec<CursorSample>,
    pub clicks: Vec<ClickEvent>,
    pub duration_ms: u64,
}

impl Session {
    pub fn save_log(&self) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self).unwrap_or_default();
        std::fs::write(self.dir.join("session.json"), json)
    }
}

pub struct ExportOptions {
    pub background: Background,
    pub max_zoom: f32,
}

/// Render sesi menjadi MP4. `progress` dipanggil 0..1.
/// Mengembalikan jalur file hasil.
pub fn export_mp4(
    session: &Session,
    out_path: &Path,
    opts: &ExportOptions,
    progress: &dyn Fn(f32),
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    if session.frames.is_empty() {
        return Err("Tidak ada frame yang terekam.".into());
    }
    // Turunkan resolusi sumber sejak awal bila melebihi batas, supaya ringan.
    let (src_w, src_h) = fit_even(session.width, session.height, 1920, 1080);
    let lay = layout(src_w, src_h);
    let duration_ms = session.duration_ms.max(500);
    let total_frames = ((duration_ms as f64 / 1000.0) * FPS as f64).ceil() as u64;
    let times: Vec<u64> = (0..total_frames).map(|i| i * 1000 / FPS as u64).collect();

    // Skala koordinat kursor/klik mengikuti penurunan resolusi sumber.
    let sx = src_w as f32 / session.width.max(1) as f32;
    let sy = src_h as f32 / session.height.max(1) as f32;
    let cursor_scaled: Vec<CursorSample> = session
        .cursor
        .iter()
        .map(|c| CursorSample { t_ms: c.t_ms, x: c.x * sx, y: c.y * sy })
        .collect();
    let smoothed = smooth_cursor(&cursor_scaled, 90.0);
    let clicks: Vec<ClickEvent> = session
        .clicks
        .iter()
        .map(|c| ClickEvent { t_ms: c.t_ms, x: c.x * sx, y: c.y * sy })
        .collect();
    let zooms = zoom_track(&clicks, &times, opts.max_zoom, src_w as f32, src_h as f32);

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut writer = Mp4Writer::create(out_path, lay.canvas_w, lay.canvas_h, FPS)?;

    // Cache frame sumber terakhir yang dimuat (banyak frame keluaran memakai sumber sama).
    let mut cached_idx: Option<usize> = None;
    let mut cached_img: Option<image::RgbaImage> = None;

    for (i, &t) in times.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Dibatalkan.".into());
        }
        // Frame sumber terdekat sebelum/sama dengan t.
        let idx = session
            .frames
            .partition_point(|f| f.t_ms <= t)
            .saturating_sub(1)
            .min(session.frames.len() - 1);
        if cached_idx != Some(idx) {
            let path = session.dir.join(&session.frames[idx].file);
            let img = image::ImageReader::open(&path)
                .map_err(|e| format!("Frame tidak terbaca: {e}"))?
                .decode()
                .map_err(|e| format!("Frame rusak: {e}"))?
                .to_rgba8();
            let img = if img.width() != src_w || img.height() != src_h {
                image::imageops::resize(&img, src_w, src_h, image::imageops::FilterType::Triangle)
            } else {
                img
            };
            cached_img = Some(img);
            cached_idx = Some(idx);
        }
        let source = cached_img.as_ref().unwrap();
        let composed = compose_frame(&FrameInput {
            source,
            zoom: zooms[i],
            cursor: cursor_at(&smoothed, t),
            clicks: &clicks,
            t_ms: t,
            background: opts.background,
            layout: lay,
        });
        let bgra = to_bgra(&composed);
        writer.write_frame(&bgra, i as u64)?;
        if i % 5 == 0 || i + 1 == times.len() {
            progress((i + 1) as f32 / times.len() as f32);
        }
    }
    writer.finish()?;
    Ok(out_path.to_path_buf())
}

/// Folder keluaran bawaan: Videos\Sorot bila ada, selain itu folder dokumen pengguna.
pub fn default_output_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let videos = PathBuf::from(&profile).join("Videos").join("Sorot");
        return videos;
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("Videos").join("Sorot");
    }
    PathBuf::from("Sorot")
}

pub fn timestamped_name() -> String {
    // Nama dari waktu sistem tanpa crate tambahan.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("sorot-{secs}.mp4")
}
