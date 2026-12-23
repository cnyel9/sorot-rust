//! Penulis MP4 memakai kemampuan video bawaan Windows.

use std::path::Path;

pub struct Mp4Writer {
    inner: platform::Writer,
}

impl Mp4Writer {
    pub fn create(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        Ok(Self { inner: platform::Writer::create(path, width, height, fps)? })
    }
    /// Frame BGRA dari atas ke bawah, ukuran persis lebar x tinggi.
    pub fn write_frame(&mut self, bgra: &[u8], frame_index: u64) -> Result<(), String> {
        self.inner.write_frame(bgra, frame_index)
    }
    pub fn finish(self) -> Result<(), String> {
        self.inner.finish()
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    pub struct Writer {
        sink: Option<IMFSinkWriter>,
        stream: u32,
        width: u32,
        height: u32,
        fps: u32,
        finished: bool,
    }

    fn err<E: std::fmt::Display>(context: &str, e: E) -> String {
        format!("{context}: {e}")
    }

    fn set_size(t: &IMFMediaType, key: &windows::core::GUID, a: u32, b: u32) -> Result<(), String> {
        let packed = ((a as u64) << 32) | b as u64;
        unsafe { t.SetUINT64(key, packed) }.map_err(|e| err("Mengatur ukuran video gagal", e))
    }

    impl Writer {
        pub fn create(path: &Path, width: u32, height: u32, fps: u32) -> Result<Self, String> {
            unsafe {
                crate::encode::debug_log("encode: CoInitializeEx");
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                crate::encode::debug_log("encode: MFStartup");
                MFStartup(MF_VERSION, MFSTARTUP_FULL)
                    .map_err(|e| err("Menyiapkan pembuat video gagal", e))?;

                // Atribut penulis: jangan perlambat, izinkan bantuan perangkat keras.
                let mut attrs: Option<IMFAttributes> = None;
                let attrs_ref = if MFCreateAttributes(&mut attrs, 2).is_ok() {
                    if let Some(a) = &attrs {
                        let _ = a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);
                        let _ = a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
                    }
                    attrs.as_ref()
                } else {
                    None
                };

                crate::encode::debug_log("encode: buat sink writer");
                let url = HSTRING::from(path.as_os_str());
                let sink = MFCreateSinkWriterFromURL(&url, None, attrs_ref)
                    .map_err(|e| err("Membuat file video gagal", e))?;

                // Jenis keluaran: video H.264 di dalam MP4.
                let out_type = MFCreateMediaType().map_err(|e| err("Menyiapkan video gagal", e))?;
                out_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;
                out_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;
                let bitrate = ((width as u64 * height as u64 * fps as u64) / 8)
                    .clamp(2_000_000, 12_000_000) as u32;
                out_type
                    .SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;
                set_size(&out_type, &MF_MT_FRAME_SIZE, width, height)?;
                set_size(&out_type, &MF_MT_FRAME_RATE, fps, 1)?;
                set_size(&out_type, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
                out_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, 2) // progresif
                    .map_err(|e| err("Menyiapkan video gagal", e))?;

                crate::encode::debug_log("encode: AddStream");
                let stream = sink
                    .AddStream(&out_type)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;

                // Jenis masukan: piksel BGRA dari atas ke bawah.
                let in_type = MFCreateMediaType().map_err(|e| err("Menyiapkan video gagal", e))?;
                in_type
                    .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;
                in_type
                    .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;
                set_size(&in_type, &MF_MT_FRAME_SIZE, width, height)?;
                set_size(&in_type, &MF_MT_FRAME_RATE, fps, 1)?;
                set_size(&in_type, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
                in_type
                    .SetUINT32(&MF_MT_INTERLACE_MODE, 2)
                    .map_err(|e| err("Menyiapkan video gagal", e))?;

                crate::encode::debug_log("encode: SetInputMediaType");
                sink.SetInputMediaType(stream, &in_type, None)
                    .map_err(|e| err("Format video tidak diterima", e))?;
                crate::encode::debug_log("encode: BeginWriting");
                sink.BeginWriting().map_err(|e| err("Mulai menulis video gagal", e))?;

                Ok(Self { sink: Some(sink), stream, width, height, fps, finished: false })
            }
        }

        pub fn write_frame(&mut self, bgra: &[u8], frame_index: u64) -> Result<(), String> {
            if frame_index < 3 { crate::encode::debug_log(&format!("encode: frame {frame_index}")); }
            let expected = (self.width * self.height * 4) as usize;
            if bgra.len() != expected {
                return Err("Ukuran frame tidak sesuai.".into());
            }
            unsafe {
                let buffer = MFCreateMemoryBuffer(expected as u32)
                    .map_err(|e| err("Menyiapkan frame gagal", e))?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                buffer
                    .Lock(&mut ptr, None, None)
                    .map_err(|e| err("Menyiapkan frame gagal", e))?;
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), ptr, expected);
                buffer.Unlock().map_err(|e| err("Menyiapkan frame gagal", e))?;
                buffer
                    .SetCurrentLength(expected as u32)
                    .map_err(|e| err("Menyiapkan frame gagal", e))?;

                let sample = MFCreateSample().map_err(|e| err("Menyiapkan frame gagal", e))?;
                sample.AddBuffer(&buffer).map_err(|e| err("Menyiapkan frame gagal", e))?;
                let duration = 10_000_000i64 / self.fps as i64;
                sample
                    .SetSampleTime(frame_index as i64 * duration)
                    .map_err(|e| err("Menyiapkan frame gagal", e))?;
                sample
                    .SetSampleDuration(duration)
                    .map_err(|e| err("Menyiapkan frame gagal", e))?;
                self.sink.as_ref().unwrap()
                    .WriteSample(self.stream, &sample)
                    .map_err(|e| err("Menulis frame gagal", e))?;
            }
            Ok(())
        }

        pub fn finish(mut self) -> Result<(), String> {
            crate::encode::debug_log("encode: Finalize");
            let result = unsafe {
                self.sink
                    .as_ref()
                    .unwrap()
                    .Finalize()
                    .map_err(|e| err("Menyelesaikan video gagal", e))
            };
            crate::encode::debug_log(&format!("encode: Finalize selesai: {:?}", result.is_ok()));
            // Lepas sink dulu, baru matikan Media Foundation.
            self.sink = None;
            self.finished = true;
            unsafe {
                let _ = MFShutdown();
                CoUninitialize();
            }
            result
        }
    }

    impl Drop for Writer {
        fn drop(&mut self) {
            // Sengaja tidak mematikan Media Foundation di sini: sink harus
            // dilepas lebih dulu, dan itu dilakukan finish(). Bila gagal di
            // tengah, hitungan MFStartup bocor satu, tidak berbahaya.
            self.sink = None;
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;

    /// Di luar Windows hanya menulis penanda, untuk uji logika saja.
    pub struct Writer {
        path: std::path::PathBuf,
        frames: u64,
    }

    impl Writer {
        pub fn create(path: &Path, _w: u32, _h: u32, _fps: u32) -> Result<Self, String> {
            Ok(Self { path: path.to_path_buf(), frames: 0 })
        }
        pub fn write_frame(&mut self, _bgra: &[u8], _i: u64) -> Result<(), String> {
            self.frames += 1;
            Ok(())
        }
        pub fn finish(self) -> Result<(), String> {
            std::fs::write(&self.path, format!("sorot-stub frames={}", self.frames))
                .map_err(|e| e.to_string())
        }
    }
}

/// Catatan tahap untuk diagnosis (hanya bila SOROT_DEBUG_LOG diatur).
pub fn debug_log(msg: &str) {
    if let Ok(path) = std::env::var("SOROT_DEBUG_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{msg}");
        }
    }
}
