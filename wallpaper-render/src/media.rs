//! GIF, WebP and Windows Media Foundation playback frames.

use image::AnimationDecoder;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("could not open media: {0}")]
    Io(#[from] std::io::Error),
    #[error("media decode failed: {0}")]
    Image(#[from] image::ImageError),
    #[error("unsupported media type: {0}")]
    Unsupported(String),
    #[error("Windows Media Foundation failed: {0}")]
    Foundation(String),
}

pub struct MediaFrame {
    pub width: u32,
    pub height: u32,
    /// Top-down BGRA pixels, as expected by the Windows DIB renderer.
    pub bgra: Vec<u8>,
}

impl MediaFrame {
    fn from_rgba(image: image::RgbaImage) -> Self {
        let (width, height) = image.dimensions();
        let mut bgra = image.into_raw();
        for pixel in bgra.chunks_mut(4) {
            let alpha = u16::from(pixel[3]);
            pixel.swap(0, 2);
            pixel[0] = (u16::from(pixel[0]) * alpha / 255) as u8;
            pixel[1] = (u16::from(pixel[1]) * alpha / 255) as u8;
            pixel[2] = (u16::from(pixel[2]) * alpha / 255) as u8;
            pixel[3] = 255;
        }
        Self {
            width,
            height,
            bgra,
        }
    }
}

type AnimationFrames = image::Frames<'static>;

enum Source {
    Static(Option<MediaFrame>),
    Animated {
        path: PathBuf,
        frames: AnimationFrames,
    },
    Video(VideoDecoder),
}

/// Frame paced decoder. Call once per host render-loop iteration and paint a
/// returned frame when it is `Some`; `None` means the previous frame stays up.
pub struct MediaDecoder {
    source: Source,
    next_due: Instant,
}

impl MediaDecoder {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let source = match extension.as_str() {
            "gif" => Source::Animated {
                path: path.to_path_buf(),
                frames: open_gif(path)?,
            },
            "webp" => {
                let file = File::open(path)?;
                let decoder = image::codecs::webp::WebPDecoder::new(BufReader::new(file))?;
                if decoder.has_animation() {
                    Source::Animated {
                        path: path.to_path_buf(),
                        frames: decoder.into_frames(),
                    }
                } else {
                    Source::Static(Some(MediaFrame::from_rgba(
                        image::DynamicImage::from_decoder(decoder)?.to_rgba8(),
                    )))
                }
            }
            "png" | "jpg" | "jpeg" | "bmp" => {
                let decoded = image::ImageReader::open(path)?
                    .with_guessed_format()?
                    .decode()?;
                Source::Static(Some(MediaFrame::from_rgba(decoded.to_rgba8())))
            }
            "mp4" | "m4v" | "mov" | "avi" | "wmv" | "mkv" | "webm" => {
                Source::Video(VideoDecoder::open(path)?)
            }
            _ => return Err(MediaError::Unsupported(extension)),
        };
        Ok(Self {
            source,
            next_due: Instant::now(),
        })
    }

    pub fn next_frame(&mut self) -> Result<Option<MediaFrame>, MediaError> {
        if Instant::now() < self.next_due {
            return Ok(None);
        }
        let (frame, delay) = match &mut self.source {
            Source::Static(frame) => (frame.take(), Duration::from_secs(1)),
            Source::Animated { path, frames } => {
                let mut next = frames.next().transpose()?;
                if next.is_none() {
                    *frames = open_animation(path)?;
                    next = frames.next().transpose()?;
                }
                match next {
                    Some(frame) => {
                        let (numerator, denominator) = frame.delay().numer_denom_ms();
                        let delay = Duration::from_micros(
                            u64::from(numerator).saturating_mul(1000)
                                / u64::from(denominator.max(1)),
                        )
                        .max(Duration::from_millis(10));
                        (Some(MediaFrame::from_rgba(frame.into_buffer())), delay)
                    }
                    None => (None, Duration::ZERO),
                }
            }
            Source::Video(video) => (video.next_frame()?, Duration::from_millis(33)),
        };
        if frame.is_some() {
            self.next_due = Instant::now() + delay;
        }
        Ok(frame)
    }
}

fn open_animation(path: &Path) -> Result<AnimationFrames, MediaError> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "gif" => open_gif(path),
        "webp" => open_webp(path),
        _ => Err(MediaError::Unsupported(path.display().to_string())),
    }
}

fn open_gif(path: &Path) -> Result<AnimationFrames, MediaError> {
    let file = File::open(path)?;
    let decoder = image::codecs::gif::GifDecoder::new(BufReader::new(file))?;
    Ok(decoder.into_frames())
}

fn open_webp(path: &Path) -> Result<AnimationFrames, MediaError> {
    let file = File::open(path)?;
    let decoder = image::codecs::webp::WebPDecoder::new(BufReader::new(file))?;
    Ok(decoder.into_frames())
}

struct VideoDecoder {
    path: PathBuf,
    reader: windows::Win32::Media::MediaFoundation::IMFSourceReader,
    width: u32,
    height: u32,
}

impl VideoDecoder {
    fn open(path: &Path) -> Result<Self, MediaError> {
        use windows::Win32::Media::MediaFoundation::{MFStartup, MFSTARTUP_FULL, MF_VERSION};
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|error| MediaError::Foundation(format!("COM initialization: {error}")))?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                windows::Win32::System::Com::CoUninitialize();
                return Err(MediaError::Foundation(format!(
                    "Media Foundation startup: {error}"
                )));
            }
        }
        match Self::create_reader(path) {
            Ok((reader, width, height)) => Ok(Self {
                path: path.to_path_buf(),
                reader,
                width,
                height,
            }),
            Err(error) => {
                unsafe {
                    let _ = windows::Win32::Media::MediaFoundation::MFShutdown();
                    windows::Win32::System::Com::CoUninitialize();
                }
                Err(error)
            }
        }
    }

    fn create_reader(
        path: &Path,
    ) -> Result<
        (
            windows::Win32::Media::MediaFoundation::IMFSourceReader,
            u32,
            u32,
        ),
        MediaError,
    > {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Media::MediaFoundation::{
            MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video, MFVideoFormat_RGB32,
            MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        };

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let reader = unsafe { MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None) }
            .map_err(|error| foundation_error("opening video", error))?;
        let media_type = unsafe { MFCreateMediaType() }
            .map_err(|error| foundation_error("creating video output type", error))?;
        unsafe {
            media_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|error| foundation_error("setting video major type", error))?;
            media_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|error| foundation_error("requesting RGB32 frames", error))?;
            reader
                .SetCurrentMediaType(stream, None, &media_type)
                .map_err(|error| foundation_error("configuring video decoder", error))?;
        }
        let current = unsafe { reader.GetCurrentMediaType(stream) }
            .map_err(|error| foundation_error("reading video dimensions", error))?;
        let size = unsafe { current.GetUINT64(&MF_MT_FRAME_SIZE) }
            .map_err(|error| foundation_error("reading video dimensions", error))?;
        let width = (size >> 32) as u32;
        let height = size as u32;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 67_108_864 {
            return Err(MediaError::Foundation(format!(
                "invalid video dimensions {width}x{height}"
            )));
        }
        Ok((reader, width, height))
    }

    fn next_frame(&mut self) -> Result<Option<MediaFrame>, MediaError> {
        use windows::Win32::Media::MediaFoundation::{
            MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        };
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        loop {
            let mut flags = 0u32;
            let mut sample = None;
            unsafe {
                self.reader
                    .ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))
                    .map_err(|error| foundation_error("decoding video frame", error))?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                (self.reader, self.width, self.height) = Self::create_reader(&self.path)?;
                continue;
            }
            let Some(sample) = sample else {
                continue;
            };
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }
                .map_err(|error| foundation_error("reading decoded video frame", error))?;
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            unsafe {
                buffer
                    .Lock(&mut data, None, Some(&mut length))
                    .map_err(|error| foundation_error("locking decoded video frame", error))?;
            }
            let expected = u64::from(self.width) * u64::from(self.height) * 4;
            let pixels = if u64::from(length) >= expected {
                let source = unsafe { std::slice::from_raw_parts(data, expected as usize) };
                let mut bgra = source.to_vec();
                for pixel in bgra.chunks_mut(4) {
                    pixel[3] = 255;
                }
                Some(bgra)
            } else {
                None
            };
            let unlock_result = unsafe { buffer.Unlock() };
            unlock_result
                .map_err(|error| foundation_error("unlocking decoded video frame", error))?;
            let bgra = pixels.ok_or_else(|| {
                MediaError::Foundation("decoded video frame was shorter than expected".into())
            })?;
            return Ok(Some(MediaFrame {
                width: self.width,
                height: self.height,
                bgra,
            }));
        }
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Media::MediaFoundation::MFShutdown();
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

fn foundation_error(context: &str, error: windows::core::Error) -> MediaError {
    MediaError::Foundation(format!("{context}: {error}"))
}
