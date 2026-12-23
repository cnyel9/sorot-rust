//! Penyusunan satu frame hasil: latar, bingkai, kursor, efek klik.

use crate::logic::{click_ripple, crop_rect, map_to_crop, ClickEvent, Pt, ZoomState};
use image::{imageops, Rgba, RgbaImage};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Background {
    Dusk,
    Dark,
    Light,
}

impl Background {
    fn colors(self) -> ((f32, f32, f32), (f32, f32, f32)) {
        match self {
            // Ungu senja ke biru dalam, diagonal.
            Background::Dusk => ((88.0, 56.0, 168.0), (24.0, 42.0, 96.0)),
            Background::Dark => ((34.0, 36.0, 44.0), (22.0, 23.0, 30.0)),
            Background::Light => ((238.0, 240.0, 246.0), (214.0, 219.0, 232.0)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub content_x: u32,
    pub content_y: u32,
    pub content_w: u32,
    pub content_h: u32,
    pub radius: f32,
}

/// Kanvas akhir: isi muat di batas, diberi ruang napas di sekelilingnya.
pub fn layout(src_w: u32, src_h: u32) -> Layout {
    let pad = 44u32;
    let (mut cw, mut ch) = crate::logic::fit_even(src_w, src_h, 1920 - pad * 2, 1080 - pad * 2);
    // Jendela sangat kecil jangan diperbesar berlebihan, tapi tetap terbaca.
    if cw < 640 && src_w > 0 {
        let scale = (640.0 / cw as f32).min(2.0);
        cw = ((cw as f32 * scale) as u32) & !1;
        ch = ((ch as f32 * scale) as u32) & !1;
    }
    Layout {
        canvas_w: cw + pad * 2,
        canvas_h: ch + pad * 2,
        content_x: pad,
        content_y: pad,
        content_w: cw,
        content_h: ch,
        radius: 18.0,
    }
}

fn blend(dst: &mut Rgba<u8>, src: (f32, f32, f32), alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    dst.0[0] = (dst.0[0] as f32 * (1.0 - a) + src.0 * a) as u8;
    dst.0[1] = (dst.0[1] as f32 * (1.0 - a) + src.1 * a) as u8;
    dst.0[2] = (dst.0[2] as f32 * (1.0 - a) + src.2 * a) as u8;
    dst.0[3] = 255;
}

/// Jarak bertanda ke kotak sudut membulat (negatif = di dalam).
fn rounded_box_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let qx = (px - cx).abs() - (w / 2.0 - r);
    let qy = (py - cy).abs() - (h / 2.0 - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r
}

pub struct FrameInput<'a> {
    pub source: &'a RgbaImage,
    pub zoom: ZoomState,
    pub cursor: Option<Pt>,
    pub clicks: &'a [ClickEvent],
    pub t_ms: u64,
    pub background: Background,
    pub layout: Layout,
}

/// Susun satu frame akhir (RGBA, siap diubah ke BGRA untuk encoder).
pub fn compose_frame(input: &FrameInput) -> RgbaImage {
    let lay = input.layout;
    let (c0, c1) = input.background.colors();
    let mut canvas = RgbaImage::new(lay.canvas_w, lay.canvas_h);

    // Latar gradasi diagonal.
    let denom = (lay.canvas_w + lay.canvas_h).max(1) as f32;
    for y in 0..lay.canvas_h {
        for x in 0..lay.canvas_w {
            let f = (x as f32 + y as f32) / denom;
            let r = c0.0 + (c1.0 - c0.0) * f;
            let g = c0.1 + (c1.1 - c0.1) * f;
            let b = c0.2 + (c1.2 - c0.2) * f;
            canvas.put_pixel(x, y, Rgba([r as u8, g as u8, b as u8, 255]));
        }
    }

    // Bayangan lembut di bawah isi: beberapa lapis kotak membulat tembus pandang.
    for (off, alpha, grow) in [(14.0f32, 0.16f32, 10.0f32), (9.0, 0.18, 5.0), (5.0, 0.20, 2.0)] {
        let sx = lay.content_x as f32 - grow;
        let sy = lay.content_y as f32 - grow + off;
        let sw = lay.content_w as f32 + grow * 2.0;
        let sh = lay.content_h as f32 + grow * 2.0;
        let x0 = sx.max(0.0) as u32;
        let y0 = sy.max(0.0) as u32;
        let x1 = ((sx + sw) as u32).min(lay.canvas_w);
        let y1 = ((sy + sh) as u32).min(lay.canvas_h);
        for y in y0..y1 {
            for x in x0..x1 {
                let d = rounded_box_sdf(x as f32, y as f32, sx, sy, sw, sh, lay.radius + grow);
                if d < 0.0 {
                    let p = canvas.get_pixel_mut(x, y);
                    blend(p, (8.0, 8.0, 14.0), alpha);
                }
            }
        }
    }

    // Potong sesuai zoom lalu ubah ukuran ke kotak isi.
    let (sw, sh) = (input.source.width(), input.source.height());
    let crop = crop_rect(input.zoom, sw as f32, sh as f32);
    let cx = (crop.x.round() as u32).min(sw.saturating_sub(2));
    let cy = (crop.y.round() as u32).min(sh.saturating_sub(2));
    let cw = (crop.w.round() as u32).clamp(2, sw - cx);
    let ch = (crop.h.round() as u32).clamp(2, sh - cy);
    let cropped = imageops::crop_imm(input.source, cx, cy, cw, ch).to_image();
    let scaled = imageops::resize(
        &cropped,
        lay.content_w,
        lay.content_h,
        imageops::FilterType::Triangle,
    );

    // Tempel isi dengan sudut membulat (tepi dihaluskan 1 piksel).
    for y in 0..lay.content_h {
        for x in 0..lay.content_w {
            let gx = lay.content_x + x;
            let gy = lay.content_y + y;
            let d = rounded_box_sdf(
                gx as f32,
                gy as f32,
                lay.content_x as f32,
                lay.content_y as f32,
                lay.content_w as f32,
                lay.content_h as f32,
                lay.radius,
            );
            if d > 0.5 {
                continue;
            }
            let src = scaled.get_pixel(x, y);
            let dst = canvas.get_pixel_mut(gx, gy);
            let a = (0.5 - d).clamp(0.0, 1.0);
            blend(dst, (src.0[0] as f32, src.0[1] as f32, src.0[2] as f32), a);
        }
    }

    // Efek klik: lingkaran membesar yang memudar.
    for click in input.clicks {
        if let Some((alpha, radius_f)) = click_ripple(click.t_ms, input.t_ms) {
            let rel = map_to_crop(Pt::new(click.x, click.y), crop);
            let center = Pt::new(
                lay.content_x as f32 + rel.x * lay.content_w as f32,
                lay.content_y as f32 + rel.y * lay.content_h as f32,
            );
            let radius = 34.0 * radius_f * input.zoom.scale.sqrt();
            draw_ring(&mut canvas, center, radius, 3.0, (255.0, 255.0, 255.0), alpha * 0.85);
            draw_ring(&mut canvas, center, radius, 1.6, (30.0, 30.0, 40.0), alpha * 0.5);
        }
    }

    // Kursor digambar ulang di posisi halus.
    if let Some(cursor) = input.cursor {
        let rel = map_to_crop(cursor, crop);
        if rel.x >= -0.05 && rel.x <= 1.05 && rel.y >= -0.05 && rel.y <= 1.05 {
            let tip = Pt::new(
                lay.content_x as f32 + rel.x * lay.content_w as f32,
                lay.content_y as f32 + rel.y * lay.content_h as f32,
            );
            let scale = (lay.content_w as f32 / crop.w).clamp(0.7, 2.2);
            draw_cursor(&mut canvas, tip, scale);
        }
    }

    canvas
}

fn draw_ring(img: &mut RgbaImage, center: Pt, radius: f32, thickness: f32, color: (f32, f32, f32), alpha: f32) {
    let r_out = radius + thickness;
    let x0 = (center.x - r_out).floor().max(0.0) as u32;
    let y0 = (center.y - r_out).floor().max(0.0) as u32;
    let x1 = ((center.x + r_out).ceil() as u32).min(img.width());
    let y1 = ((center.y + r_out).ceil() as u32).min(img.height());
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = x as f32 - center.x;
            let dy = y as f32 - center.y;
            let dist = (dx * dx + dy * dy).sqrt();
            let edge = (thickness / 2.0 - (dist - radius).abs() + 0.5).clamp(0.0, 1.0);
            if edge > 0.0 {
                let p = img.get_pixel_mut(x, y);
                blend(p, color, alpha * edge);
            }
        }
    }
}

/// Panah kursor klasik: putih bergaris tepi gelap, ujung di titik klik.
fn draw_cursor(img: &mut RgbaImage, tip: Pt, scale: f32) {
    // Bentuk panah dalam satuan dasar (lebar 12, tinggi 19).
    let shape: [(f32, f32); 7] = [
        (0.0, 0.0),
        (0.0, 16.5),
        (4.4, 12.6),
        (6.8, 18.6),
        (9.3, 17.6),
        (6.9, 11.8),
        (11.6, 11.8),
    ];
    let pts: Vec<Pt> = shape
        .iter()
        .map(|(x, y)| Pt::new(tip.x + x * scale, tip.y + y * scale))
        .collect();
    let x0 = (tip.x - 2.0 * scale).floor().max(0.0) as u32;
    let y0 = (tip.y - 2.0 * scale).floor().max(0.0) as u32;
    let x1 = ((tip.x + 14.0 * scale).ceil() as u32).min(img.width());
    let y1 = ((tip.y + 21.0 * scale).ceil() as u32).min(img.height());
    for y in y0..y1 {
        for x in x0..x1 {
            let p = Pt::new(x as f32 + 0.5, y as f32 + 0.5);
            let d = polygon_distance(p, &pts);
            let inside = point_in_polygon(p, &pts);
            let signed = if inside { -d } else { d };
            // Garis tepi gelap selebar kira-kira 1,4 piksel.
            if signed < 1.4 * scale.max(0.8) {
                let px = img.get_pixel_mut(x, y);
                if signed < -0.6 {
                    blend(px, (255.0, 255.0, 255.0), 1.0);
                } else {
                    let a = ((1.4 * scale.max(0.8) - signed) / 1.2).clamp(0.0, 1.0);
                    blend(px, (24.0, 24.0, 32.0), a);
                }
            }
        }
    }
}

fn point_in_polygon(p: Pt, pts: &[Pt]) -> bool {
    let mut inside = false;
    let n = pts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > p.y) != (b.y > p.y) {
            let x_int = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn polygon_distance(p: Pt, pts: &[Pt]) -> f32 {
    let mut best = f32::MAX;
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        best = best.min(segment_distance(p, a, b));
    }
    best
}

fn segment_distance(p: Pt, a: Pt, b: Pt) -> f32 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len2 = abx * abx + aby * aby;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        ((p.x - a.x) * abx + (p.y - a.y) * aby) / len2
    }
    .clamp(0.0, 1.0);
    let dx = p.x - (a.x + abx * t);
    let dy = p.y - (a.y + aby * t);
    (dx * dx + dy * dy).sqrt()
}

/// RGBA ke BGRA untuk encoder.
pub fn to_bgra(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity((img.width() * img.height() * 4) as usize);
    for p in img.pixels() {
        out.extend_from_slice(&[p.0[2], p.0[1], p.0[0], 255]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_fits_bounds() {
        let l = layout(1920, 1080);
        assert!(l.canvas_w <= 1920 && l.canvas_h <= 1080);
        assert_eq!(l.canvas_w % 2, 0);
        assert_eq!(l.canvas_h % 2, 0);
        let small = layout(800, 600);
        assert!(small.content_w >= 800);
    }

    #[test]
    fn compose_produces_canvas_with_cursor() {
        let src = RgbaImage::from_pixel(640, 360, Rgba([200, 200, 200, 255]));
        let lay = layout(640, 360);
        let out = compose_frame(&FrameInput {
            source: &src,
            zoom: ZoomState { scale: 1.0, center: Pt::new(320.0, 180.0) },
            cursor: Some(Pt::new(320.0, 180.0)),
            clicks: &[ClickEvent { t_ms: 100, x: 320.0, y: 180.0 }],
            t_ms: 200,
            background: Background::Dusk,
            layout: lay,
        });
        assert_eq!(out.width(), lay.canvas_w);
        assert_eq!(out.height(), lay.canvas_h);
        // Sudut kanvas adalah latar, bukan isi abu-abu.
        let corner = out.get_pixel(2, 2);
        assert!(corner.0[2] > corner.0[0], "latar senja harus kebiruan");
        // Tengah isi tetap terang.
        let mid = out.get_pixel(lay.canvas_w / 2, lay.canvas_h / 4);
        assert!(mid.0[0] > 150);
    }

    #[test]
    fn bgra_swaps_channels() {
        let img = RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, 255]));
        assert_eq!(to_bgra(&img), vec![30, 20, 10, 255]);
    }
}
