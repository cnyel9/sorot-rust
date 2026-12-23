//! Logika murni: zoom otomatis, penghalusan kursor, pemetaan koordinat.
//! Tanpa ketergantungan platform supaya bisa diuji di mana saja.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn lerp(self, other: Pt, t: f32) -> Pt {
        Pt::new(self.x + (other.x - self.x) * t, self.y + (other.y - self.y) * t)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct CursorSample {
    pub t_ms: u64,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ClickEvent {
    pub t_ms: u64,
    pub x: f32,
    pub y: f32,
}

/// Penghalusan kursor: rata-rata bergerak eksponensial terhadap waktu.
/// tau_ms kecil = mengikuti cepat, besar = lebih halus tapi tertinggal.
pub fn smooth_cursor(samples: &[CursorSample], tau_ms: f32) -> Vec<CursorSample> {
    let mut out = Vec::with_capacity(samples.len());
    let mut cur: Option<Pt> = None;
    let mut prev_t = 0u64;
    for s in samples {
        let p = Pt::new(s.x, s.y);
        let next = match cur {
            None => p,
            Some(c) => {
                let dt = s.t_ms.saturating_sub(prev_t) as f32;
                let alpha = 1.0 - (-dt / tau_ms.max(1.0)).exp();
                c.lerp(p, alpha.clamp(0.0, 1.0))
            }
        };
        cur = Some(next);
        prev_t = s.t_ms;
        out.push(CursorSample { t_ms: s.t_ms, x: next.x, y: next.y });
    }
    out
}

/// Posisi kursor (sudah halus) pada waktu t, interpolasi linear antar sampel.
pub fn cursor_at(samples: &[CursorSample], t_ms: u64) -> Option<Pt> {
    if samples.is_empty() {
        return None;
    }
    if t_ms <= samples[0].t_ms {
        return Some(Pt::new(samples[0].x, samples[0].y));
    }
    let last = samples[samples.len() - 1];
    if t_ms >= last.t_ms {
        return Some(Pt::new(last.x, last.y));
    }
    let idx = samples.partition_point(|s| s.t_ms <= t_ms);
    let a = samples[idx - 1];
    let b = samples[idx];
    let span = (b.t_ms - a.t_ms).max(1) as f32;
    let f = (t_ms - a.t_ms) as f32 / span;
    Some(Pt::new(a.x, a.y).lerp(Pt::new(b.x, b.y), f))
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Amplop zoom satu klik: naik sebelum klik, tahan, lalu turun.
/// Mengembalikan 0..1.
pub fn click_envelope(click_t_ms: u64, t_ms: u64) -> f32 {
    let rel = t_ms as i64 - click_t_ms as i64;
    const RISE_START: i64 = -450;
    const RISE_END: i64 = 150;
    const HOLD_END: i64 = 1150;
    const FALL_END: i64 = 1750;
    if rel < RISE_START || rel > FALL_END {
        0.0
    } else if rel < RISE_END {
        smoothstep((rel - RISE_START) as f32 / (RISE_END - RISE_START) as f32)
    } else if rel <= HOLD_END {
        1.0
    } else {
        1.0 - smoothstep((rel - HOLD_END) as f32 / (FALL_END - HOLD_END) as f32)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ZoomState {
    pub scale: f32,
    pub center: Pt,
}

/// Target zoom pada waktu t dari semua klik.
/// Pusat adalah rata-rata tertimbang posisi klik menurut amplopnya.
pub fn zoom_target(clicks: &[ClickEvent], t_ms: u64, max_scale: f32, frame_center: Pt) -> ZoomState {
    let mut best = 0.0f32;
    let mut wsum = 0.0f32;
    let mut acc = Pt::new(0.0, 0.0);
    for c in clicks {
        let e = click_envelope(c.t_ms, t_ms);
        if e > 0.0 {
            best = best.max(e);
            wsum += e;
            acc.x += c.x * e;
            acc.y += c.y * e;
        }
    }
    if wsum <= 0.001 {
        return ZoomState { scale: 1.0, center: frame_center };
    }
    let center = Pt::new(acc.x / wsum, acc.y / wsum);
    ZoomState { scale: 1.0 + (max_scale - 1.0) * best, center }
}

/// Rangkaian zoom per frame yang dihaluskan antar frame supaya tidak melompat.
pub fn zoom_track(
    clicks: &[ClickEvent],
    frame_times_ms: &[u64],
    max_scale: f32,
    frame_w: f32,
    frame_h: f32,
) -> Vec<ZoomState> {
    let center0 = Pt::new(frame_w / 2.0, frame_h / 2.0);
    let mut out = Vec::with_capacity(frame_times_ms.len());
    let mut cur = ZoomState { scale: 1.0, center: center0 };
    let mut prev_t: Option<u64> = None;
    for &t in frame_times_ms {
        let target = zoom_target(clicks, t, max_scale, center0);
        let dt = prev_t.map(|p| t.saturating_sub(p) as f32).unwrap_or(33.0);
        // Konstanta waktu 140 ms: cukup halus, tetap terasa responsif.
        let alpha = (1.0 - (-dt / 140.0).exp()).clamp(0.0, 1.0);
        cur.scale += (target.scale - cur.scale) * alpha;
        cur.center = cur.center.lerp(target.center, alpha);
        if cur.scale < 1.001 {
            cur.scale = 1.0;
            cur.center = center0;
        }
        out.push(cur);
        prev_t = Some(t);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Kotak potong untuk zoom, selalu di dalam frame.
pub fn crop_rect(zoom: ZoomState, frame_w: f32, frame_h: f32) -> CropRect {
    let scale = zoom.scale.max(1.0);
    let w = frame_w / scale;
    let h = frame_h / scale;
    let x = (zoom.center.x - w / 2.0).clamp(0.0, (frame_w - w).max(0.0));
    let y = (zoom.center.y - h / 2.0).clamp(0.0, (frame_h - h).max(0.0));
    CropRect { x, y, w, h }
}

/// Petakan titik di frame sumber ke koordinat di dalam kotak potong (0..1).
pub fn map_to_crop(p: Pt, crop: CropRect) -> Pt {
    Pt::new((p.x - crop.x) / crop.w, (p.y - crop.y) / crop.h)
}

/// Kekuatan efek klik (0..1) dan radius relatif pada waktu t untuk satu klik.
pub fn click_ripple(click_t_ms: u64, t_ms: u64) -> Option<(f32, f32)> {
    let rel = t_ms as i64 - click_t_ms as i64;
    if !(0..=450).contains(&rel) {
        return None;
    }
    let f = rel as f32 / 450.0;
    Some((1.0 - f, 0.25 + 0.75 * f))
}

/// Ukuran keluaran: muat di batas maksimum, genap, aspek dipertahankan.
pub fn fit_even(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (2, 2);
    }
    let scale = (max_w as f32 / src_w as f32).min(max_h as f32 / src_h as f32).min(1.0);
    let mut w = ((src_w as f32 * scale).round() as u32).max(2);
    let mut h = ((src_h as f32 * scale).round() as u32).max(2);
    w -= w % 2;
    h -= h % 2;
    (w.max(2), h.max(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_rises_holds_falls() {
        assert_eq!(click_envelope(1000, 0), 0.0);
        assert!(click_envelope(1000, 800) > 0.0 && click_envelope(1000, 800) < 1.0);
        assert_eq!(click_envelope(1000, 1200), 1.0);
        assert!(click_envelope(1000, 2500) < 1.0);
        assert_eq!(click_envelope(1000, 4000), 0.0);
    }

    #[test]
    fn zoom_targets_click_position() {
        let clicks = [ClickEvent { t_ms: 1000, x: 300.0, y: 200.0 }];
        let z = zoom_target(&clicks, 1200, 1.8, Pt::new(960.0, 540.0));
        assert!((z.scale - 1.8).abs() < 0.01);
        assert!((z.center.x - 300.0).abs() < 0.01);
        let idle = zoom_target(&clicks, 9000, 1.8, Pt::new(960.0, 540.0));
        assert_eq!(idle.scale, 1.0);
    }

    #[test]
    fn zoom_track_is_smooth_and_returns() {
        let clicks = [ClickEvent { t_ms: 1000, x: 1500.0, y: 800.0 }];
        let times: Vec<u64> = (0..180).map(|i| i * 33).collect();
        let track = zoom_track(&clicks, &times, 1.8, 1920.0, 1080.0);
        for w in track.windows(2) {
            assert!((w[1].scale - w[0].scale).abs() < 0.08, "lompatan zoom terlalu besar");
        }
        assert!(track.iter().map(|z| z.scale).fold(0.0f32, f32::max) > 1.6);
        assert_eq!(track[track.len() - 1].scale, 1.0);
    }

    #[test]
    fn crop_stays_inside_frame_at_corners() {
        for (cx, cy) in [(0.0, 0.0), (1920.0, 0.0), (0.0, 1080.0), (1920.0, 1080.0)] {
            let c = crop_rect(ZoomState { scale: 1.8, center: Pt::new(cx, cy) }, 1920.0, 1080.0);
            assert!(c.x >= 0.0 && c.y >= 0.0);
            assert!(c.x + c.w <= 1920.01 && c.y + c.h <= 1080.01);
        }
    }

    #[test]
    fn smoothing_reduces_jitter() {
        let samples: Vec<CursorSample> = (0..30)
            .map(|i| CursorSample {
                t_ms: i * 33,
                x: 500.0 + if i % 2 == 0 { 6.0 } else { -6.0 },
                y: 400.0,
            })
            .collect();
        let sm = smooth_cursor(&samples, 90.0);
        let raw_jump = (samples[10].x - samples[9].x).abs();
        let sm_jump = (sm[10].x - sm[9].x).abs();
        assert!(sm_jump < raw_jump * 0.6);
        assert!((sm[29].x - 500.0).abs() < 6.0);
    }

    #[test]
    fn cursor_at_interpolates() {
        let s = [
            CursorSample { t_ms: 0, x: 0.0, y: 0.0 },
            CursorSample { t_ms: 100, x: 100.0, y: 50.0 },
        ];
        let p = cursor_at(&s, 50).unwrap();
        assert!((p.x - 50.0).abs() < 0.01 && (p.y - 25.0).abs() < 0.01);
        assert!(cursor_at(&[], 0).is_none());
    }

    #[test]
    fn ripple_only_after_click() {
        assert!(click_ripple(1000, 900).is_none());
        let (alpha, radius) = click_ripple(1000, 1225).unwrap();
        assert!(alpha > 0.0 && alpha < 1.0 && radius > 0.25);
        assert!(click_ripple(1000, 2000).is_none());
    }

    #[test]
    fn fit_even_caps_and_evens() {
        assert_eq!(fit_even(2560, 1440, 1920, 1080), (1920, 1080));
        let (w, h) = fit_even(1366, 768, 1920, 1080);
        assert_eq!((w, h), (1366, 768));
        let (w, h) = fit_even(1001, 701, 1920, 1080);
        assert_eq!(w % 2, 0);
        assert_eq!(h % 2, 0);
    }
}
