//! Penangkapan layar/jendela dan pelacakan kursor.
//! Windows memakai antarmuka sistem bawaan; platform lain hanya untuk uji logika.

use crate::session::{FrameRef, Session, FPS};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub handle: isize,
    pub title: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    FullScreen,
    Window(isize),
}

pub struct RecordHandle {
    pub stop: Arc<AtomicBool>,
    pub started: Instant,
    pub join: Option<std::thread::JoinHandle<Result<Session, String>>>,
}

impl RecordHandle {
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
    pub fn is_finished(&self) -> bool {
        self.join.as_ref().map(|j| j.is_finished()).unwrap_or(true)
    }
    pub fn finish(mut self) -> Result<Session, String> {
        self.stop.store(true, Ordering::Relaxed);
        match self.join.take() {
            Some(j) => j.join().unwrap_or_else(|_| Err("Perekaman berhenti mendadak.".into())),
            None => Err("Perekaman sudah selesai.".into()),
        }
    }
}

pub fn start_recording(target: Target) -> Result<RecordHandle, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let join = std::thread::spawn(move || record_loop(target, stop_thread));
    Ok(RecordHandle { stop, started: Instant::now(), join: Some(join) })
}

fn temp_session_dir() -> PathBuf {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("sorot-{secs}"))
}

fn record_loop(target: Target, stop: Arc<AtomicBool>) -> Result<Session, String> {
    let dir = temp_session_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut grabber = platform::Grabber::new(target)?;
    let (width, height) = grabber.size();
    let start = Instant::now();
    let frame_dur = Duration::from_millis(1000 / FPS as u64);
    let mut frames: Vec<FrameRef> = Vec::new();
    let mut cursor = Vec::new();
    let mut clicks = Vec::new();
    let mut prev_left = false;
    let mut prev_f9 = false;
    let mut index: u64 = 0;

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let tick_start = Instant::now();
        let t_ms = start.elapsed().as_millis() as u64;

        // Tombol F9 untuk berhenti dari mana saja.
        let f9 = platform::key_down(0x78);
        if f9 && !prev_f9 && t_ms > 400 {
            break;
        }
        prev_f9 = f9;

        if let Some((rgb, w, h)) = grabber.grab() {
            let file = format!("frame-{index:06}.jpg");
            let img = image::RgbImage::from_raw(w, h, rgb)
                .ok_or_else(|| "Frame tidak valid.".to_string())?;
            let path = dir.join(&file);
            let mut buf = std::io::BufWriter::new(
                std::fs::File::create(&path).map_err(|e| e.to_string())?,
            );
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
            img.write_with_encoder(encoder).map_err(|e| e.to_string())?;
            frames.push(FrameRef { t_ms, file });
            index += 1;
        }

        if let Some((cx, cy)) = grabber.cursor_relative() {
            cursor.push(crate::logic::CursorSample { t_ms, x: cx, y: cy });
            let left = platform::key_down(0x01);
            if left && !prev_left {
                clicks.push(crate::logic::ClickEvent { t_ms, x: cx, y: cy });
            }
            prev_left = left;
        }

        let spent = tick_start.elapsed();
        if spent < frame_dur {
            std::thread::sleep(frame_dur - spent);
        }
    }

    if frames.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err("Tidak ada yang terekam. Coba lagi ya.".into());
    }
    let session = Session {
        dir,
        width,
        height,
        frames,
        cursor,
        clicks,
        duration_ms: start.elapsed().as_millis() as u64,
    };
    let _ = session.save_log();
    Ok(session)
}

pub fn list_windows() -> Vec<WindowInfo> {
    platform::list_windows()
}

pub fn enable_dpi_awareness() {
    platform::enable_dpi_awareness();
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod platform {
    use super::{Target, WindowInfo};
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Hdc = *mut c_void;
    type Hbitmap = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels: i32,
        y_pels: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 3],
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn GetDC(hwnd: Hwnd) -> Hdc;
        fn ReleaseDC(hwnd: Hwnd, dc: Hdc) -> i32;
        fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
        fn EnumWindows(cb: extern "system" fn(Hwnd, isize) -> i32, param: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn GetCursorPos(point: *mut Point) -> i32;
        fn GetAsyncKeyState(vk: i32) -> i16;
        fn PrintWindow(hwnd: Hwnd, dc: Hdc, flags: u32) -> i32;
        fn SetProcessDpiAwarenessContext(context: isize) -> i32;
        fn SetProcessDPIAware() -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: Hdc) -> Hdc;
        fn CreateDIBSection(
            dc: Hdc,
            info: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut c_void,
            section: *mut c_void,
            offset: u32,
        ) -> Hbitmap;
        fn SelectObject(dc: Hdc, obj: *mut c_void) -> *mut c_void;
        fn BitBlt(
            dst: Hdc,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            src: Hdc,
            sx: i32,
            sy: i32,
            rop: u32,
        ) -> i32;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn DeleteDC(dc: Hdc) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    const SRCCOPY: u32 = 0x00CC_0020;
    const CAPTUREBLT: u32 = 0x4000_0000;
    const PW_RENDERFULLCONTENT: u32 = 2;

    pub fn enable_dpi_awareness() {
        unsafe {
            // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
            if SetProcessDpiAwarenessContext(-4) == 0 {
                SetProcessDPIAware();
            }
        }
    }

    pub fn key_down(vk: i32) -> bool {
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }

    extern "system" fn enum_cb(hwnd: Hwnd, param: isize) -> i32 {
        let list = unsafe { &mut *(param as *mut Vec<WindowInfo>) };
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == GetCurrentProcessId() {
                return 1;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return 1;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
            if copied <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..copied as usize]);
            let mut rect = Rect::default();
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return 1;
            }
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            if w < 160 || h < 100 {
                return 1;
            }
            list.push(WindowInfo { handle: hwnd as isize, title, width: w, height: h });
        }
        1
    }

    pub fn list_windows() -> Vec<WindowInfo> {
        let mut list: Vec<WindowInfo> = Vec::new();
        unsafe {
            EnumWindows(enum_cb, &mut list as *mut Vec<WindowInfo> as isize);
        }
        list.truncate(40);
        list
    }

    pub struct Grabber {
        target: Target,
        origin_x: i32,
        origin_y: i32,
        width: u32,
        height: u32,
        mem_dc: Hdc,
        bitmap: Hbitmap,
        bits: *mut u8,
        old_obj: *mut c_void,
    }

    // Pegangan sistem hanya dipakai dari thread perekaman ini.
    unsafe impl Send for Grabber {}

    impl Grabber {
        pub fn new(target: Target) -> Result<Self, String> {
            let (origin_x, origin_y, width, height) = unsafe {
                match target {
                    Target::FullScreen => {
                        // Layar utama saja: paling stabil dan sesuai harapan kebanyakan orang.
                        let w = GetSystemMetrics(0); // SM_CXSCREEN
                        let h = GetSystemMetrics(1); // SM_CYSCREEN
                        (0, 0, w, h)
                    }
                    Target::Window(handle) => {
                        let mut rect = Rect::default();
                        if GetWindowRect(handle as Hwnd, &mut rect) == 0 {
                            return Err("Jendela itu sudah tertutup.".into());
                        }
                        (rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top)
                    }
                }
            };
            if width < 16 || height < 16 {
                return Err("Ukuran yang direkam terlalu kecil.".into());
            }
            unsafe {
                let screen_dc = GetDC(std::ptr::null_mut());
                let mem_dc = CreateCompatibleDC(screen_dc);
                let info = BitmapInfo {
                    header: BitmapInfoHeader {
                        size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                        width,
                        height: -height, // atas ke bawah
                        planes: 1,
                        bit_count: 32,
                        compression: 0, // BI_RGB
                        size_image: 0,
                        x_pels: 0,
                        y_pels: 0,
                        clr_used: 0,
                        clr_important: 0,
                    },
                    colors: [0; 3],
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let bitmap = CreateDIBSection(
                    mem_dc,
                    &info,
                    0,
                    &mut bits,
                    std::ptr::null_mut(),
                    0,
                );
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                if bitmap.is_null() || bits.is_null() {
                    if !mem_dc.is_null() {
                        DeleteDC(mem_dc);
                    }
                    return Err("Gagal menyiapkan penangkapan layar.".into());
                }
                let old_obj = SelectObject(mem_dc, bitmap);
                Ok(Self {
                    target,
                    origin_x,
                    origin_y,
                    width: width as u32,
                    height: height as u32,
                    mem_dc,
                    bitmap,
                    bits: bits as *mut u8,
                    old_obj,
                })
            }
        }

        pub fn size(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn refresh_window_origin(&mut self) {
            if let Target::Window(handle) = self.target {
                let mut rect = Rect::default();
                unsafe {
                    if GetWindowRect(handle as Hwnd, &mut rect) != 0 {
                        self.origin_x = rect.left;
                        self.origin_y = rect.top;
                    }
                }
            }
        }

        /// Satu frame RGB (atas ke bawah). None bila gagal sesaat.
        pub fn grab(&mut self) -> Option<(Vec<u8>, u32, u32)> {
            self.refresh_window_origin();
            let ok = unsafe {
                match self.target {
                    Target::FullScreen => {
                        let screen_dc = GetDC(std::ptr::null_mut());
                        let r = BitBlt(
                            self.mem_dc,
                            0,
                            0,
                            self.width as i32,
                            self.height as i32,
                            screen_dc,
                            self.origin_x,
                            self.origin_y,
                            SRCCOPY | CAPTUREBLT,
                        );
                        ReleaseDC(std::ptr::null_mut(), screen_dc);
                        r != 0
                    }
                    Target::Window(handle) => {
                        let hwnd = handle as Hwnd;
                        if PrintWindow(hwnd, self.mem_dc, PW_RENDERFULLCONTENT) != 0 {
                            true
                        } else {
                            // Cadangan: potong dari layar pada posisi jendela.
                            let screen_dc = GetDC(std::ptr::null_mut());
                            let r = BitBlt(
                                self.mem_dc,
                                0,
                                0,
                                self.width as i32,
                                self.height as i32,
                                screen_dc,
                                self.origin_x,
                                self.origin_y,
                                SRCCOPY | CAPTUREBLT,
                            );
                            ReleaseDC(std::ptr::null_mut(), screen_dc);
                            r != 0
                        }
                    }
                }
            };
            if !ok {
                return None;
            }
            let pixels = (self.width * self.height) as usize;
            let mut rgb = vec![0u8; pixels * 3];
            unsafe {
                let src = std::slice::from_raw_parts(self.bits, pixels * 4);
                for i in 0..pixels {
                    rgb[i * 3] = src[i * 4 + 2];
                    rgb[i * 3 + 1] = src[i * 4 + 1];
                    rgb[i * 3 + 2] = src[i * 4];
                }
            }
            Some((rgb, self.width, self.height))
        }

        pub fn cursor_relative(&mut self) -> Option<(f32, f32)> {
            self.refresh_window_origin();
            let mut pt = Point::default();
            let ok = unsafe { GetCursorPos(&mut pt) };
            if ok == 0 {
                return None;
            }
            Some(((pt.x - self.origin_x) as f32, (pt.y - self.origin_y) as f32))
        }
    }

    impl Drop for Grabber {
        fn drop(&mut self) {
            unsafe {
                if !self.mem_dc.is_null() {
                    SelectObject(self.mem_dc, self.old_obj);
                    DeleteDC(self.mem_dc);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Bukan Windows: hanya agar logika bisa diuji di mesin pengembangan.
// ---------------------------------------------------------------------------
#[cfg(not(windows))]
mod platform {
    use super::{Target, WindowInfo};

    pub fn enable_dpi_awareness() {}
    pub fn key_down(_vk: i32) -> bool {
        false
    }
    pub fn list_windows() -> Vec<WindowInfo> {
        Vec::new()
    }

    pub struct Grabber {
        width: u32,
        height: u32,
        frame: u32,
    }

    impl Grabber {
        pub fn new(_target: Target) -> Result<Self, String> {
            Ok(Self { width: 1280, height: 720, frame: 0 })
        }
        pub fn size(&self) -> (u32, u32) {
            (self.width, self.height)
        }
        pub fn grab(&mut self) -> Option<(Vec<u8>, u32, u32)> {
            self.frame += 1;
            let mut rgb = vec![0u8; (self.width * self.height * 3) as usize];
            for y in 0..self.height {
                for x in 0..self.width {
                    let i = ((y * self.width + x) * 3) as usize;
                    rgb[i] = (x * 255 / self.width) as u8;
                    rgb[i + 1] = (y * 255 / self.height) as u8;
                    rgb[i + 2] = 160;
                }
            }
            Some((rgb, self.width, self.height))
        }
        pub fn cursor_relative(&mut self) -> Option<(f32, f32)> {
            Some((self.width as f32 / 2.0, self.height as f32 / 2.0))
        }
    }
}
