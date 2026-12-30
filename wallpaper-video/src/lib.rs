//! Media decoding and GPU video playback for the Windows wallpaper host.

#[cfg(windows)]
mod gpu_video;
mod media;

#[cfg(windows)]
pub use gpu_video::GpuVideo;
pub use media::{MediaDecoder, MediaError, MediaFrame};

#[cfg(windows)]
pub fn open_gpu_video(
    hwnd: isize,
    path: &std::path::Path,
    width: u32,
    height: u32,
) -> Result<GpuVideo, MediaError> {
    GpuVideo::open(hwnd, path, width, height)
}

pub fn open_media_decoder(path: &std::path::Path) -> Result<MediaDecoder, MediaError> {
    MediaDecoder::open(path)
}
