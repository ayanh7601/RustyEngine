//! NV12 Media Foundation decode followed by a D3D11 video-processor blit.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{BOOL, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::media::MediaError;

/// Declared last in `GpuVideo`, so every COM object is released before MF/COM.
struct Runtime;

impl Runtime {
    fn start() -> Result<Self, MediaError> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(context("COM initialization"))?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(context("Media Foundation startup")(error));
            }
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

fn context(what: &'static str) -> impl Fn(windows::core::Error) -> MediaError {
    move |error| MediaError::Foundation(format!("{what}: {error}"))
}

fn missing(what: &str) -> MediaError {
    MediaError::Foundation(format!("no {what}"))
}

#[derive(Clone, Copy)]
struct VideoColorInfo {
    matrix: YuvMatrix,
    range: NominalRange,
}

#[derive(Clone, Copy)]
enum YuvMatrix {
    Bt601,
    Bt709,
}

impl YuvMatrix {
    fn name(self) -> &'static str {
        match self {
            Self::Bt601 => "BT.601",
            Self::Bt709 => "BT.709",
        }
    }

    fn is_bt709(self) -> bool {
        matches!(self, Self::Bt709)
    }
}

#[derive(Clone, Copy)]
enum NominalRange {
    Full,
    Limited,
}

impl NominalRange {
    fn name(self) -> &'static str {
        match self {
            Self::Full => "0_255",
            Self::Limited => "16_235",
        }
    }

    fn video_processor_value(self) -> u32 {
        match self {
            Self::Full => 1,
            Self::Limited => 2,
        }
    }
}

impl VideoColorInfo {
    fn dxgi_input_space(self) -> (DXGI_COLOR_SPACE_TYPE, &'static str) {
        match (self.matrix, self.range) {
            (YuvMatrix::Bt709, NominalRange::Limited) => (
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                "YCBCR_STUDIO_G22_LEFT_P709",
            ),
            (YuvMatrix::Bt709, NominalRange::Full) => (
                DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
                "YCBCR_FULL_G22_LEFT_P709",
            ),
            (YuvMatrix::Bt601, NominalRange::Limited) => (
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
                "YCBCR_STUDIO_G22_LEFT_P601",
            ),
            (YuvMatrix::Bt601, NominalRange::Full) => (
                DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
                "YCBCR_FULL_G22_LEFT_P601",
            ),
        }
    }

    fn legacy_input_space(self) -> D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        let ycbcr_matrix = u32::from(self.matrix.is_bt709()) << 2;
        let nominal_range = self.range.video_processor_value() << 4;
        D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
            // Usage=0, RGB_Range=0, YCbCr_xvYCC=0.
            _bitfield: ycbcr_matrix | nominal_range,
        }
    }

    fn legacy_output_space(self) -> D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        let ycbcr_matrix = u32::from(self.matrix.is_bt709()) << 2;
        D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
            // Usage=0, RGB_Range=0 (full), Nominal_Range=1 (0_255).
            _bitfield: ycbcr_matrix | (1 << 4),
        }
    }
}

pub struct GpuVideo {
    // Declaration order matters: release all MF/D3D objects before Runtime.
    reader: IMFSourceReader,
    swap_chain: IDXGISwapChain1,
    input_view: Option<((usize, u32), ID3D11VideoProcessorInputView)>,
    output_views: HashMap<u32, ID3D11VideoProcessorOutputView>,
    processor: Option<ID3D11VideoProcessor>,
    _processor_enum: Option<ID3D11VideoProcessorEnumerator>,
    processor_input_size: Option<(u32, u32)>,
    color_info: VideoColorInfo,
    processor_settings_logged: bool,
    video_context: ID3D11VideoContext,
    context: ID3D11DeviceContext,
    _manager: IMFDXGIDeviceManager,
    _device: ID3D11Device,
    width: u32,
    height: u32,
    client_width: u32,
    client_height: u32,
    decoder_texture_logged: bool,
    last_presented_backbuffer: Option<u32>,
    next_due: Instant,
    _runtime: Runtime,
}

impl GpuVideo {
    /// Opens a GPU video session and paints its first frame into the host window.
    pub fn open(
        hwnd: isize,
        path: &Path,
        client_width: u32,
        client_height: u32,
    ) -> Result<Self, MediaError> {
        if client_width == 0 || client_height == 0 {
            return Err(MediaError::Foundation("host client area is empty".into()));
        }
        let runtime = Runtime::start()?;
        let (device, context_) = create_device()?;
        let video_context: ID3D11VideoContext = context_
            .cast()
            .map_err(context("querying D3D11 video context"))?;
        let manager = create_manager(&device)?;
        let (reader, width, height, color_info) = create_reader(path, &manager)?;
        let (swap_chain, swap_mode, buffer_count) =
            create_swap_chain(&device, HWND(hwnd as *mut _), client_width, client_height)?;
        tracing::info!(
            "gpu video: swapchain {swap_mode} {client_width}x{client_height} buffers={buffer_count}"
        );

        let mut video = Self {
            reader,
            swap_chain,
            input_view: None,
            output_views: HashMap::new(),
            processor: None,
            _processor_enum: None,
            processor_input_size: None,
            color_info,
            processor_settings_logged: false,
            video_context,
            context: context_,
            _manager: manager,
            _device: device,
            width,
            height,
            client_width,
            client_height,
            decoder_texture_logged: false,
            last_presented_backbuffer: None,
            next_due: Instant::now(),
            _runtime: runtime,
        };
        video.present_next()?;
        Ok(video)
    }

    /// How long the caller can sleep before another frame is due.
    pub fn until_due(&self) -> Duration {
        self.next_due.saturating_duration_since(Instant::now())
    }

    pub fn size(&self) -> (u32, u32) {
        (self.client_width, self.client_height)
    }

    fn ensure_processor(&mut self, input_width: u32, input_height: u32) -> Result<(), MediaError> {
        if self.processor_input_size == Some((input_width, input_height)) {
            return Ok(());
        }
        let video_device: ID3D11VideoDevice = self
            ._device
            .cast()
            .map_err(context("querying D3D11 video device"))?;
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 30,
                Denominator: 1,
            },
            InputWidth: input_width,
            InputHeight: input_height,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            OutputWidth: self.client_width,
            OutputHeight: self.client_height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let processor_enum = unsafe { video_device.CreateVideoProcessorEnumerator(&content) }
            .map_err(context("creating video processor enumerator"))?;
        let processor = unsafe { video_device.CreateVideoProcessor(&processor_enum, 0) }
            .map_err(context("creating video processor"))?;
        unsafe {
            self.video_context
                .VideoProcessorSetStreamAutoProcessingMode(&processor, 0, BOOL(0));
            self.video_context.VideoProcessorSetOutputAlphaFillMode(
                &processor,
                D3D11_VIDEO_PROCESSOR_ALPHA_FILL_MODE_OPAQUE,
                0,
            );
        }
        let color_space_path = if let Ok(video_context1) =
            self.video_context.cast::<ID3D11VideoContext1>()
        {
            let (input_space, _) = self.color_info.dxgi_input_space();
            unsafe {
                video_context1.VideoProcessorSetStreamColorSpace1(&processor, 0, input_space);
                video_context1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
            }
            "ID3D11VideoContext1 color spaces"
        } else {
            let input_space = self.color_info.legacy_input_space();
            let output_space = self.color_info.legacy_output_space();
            unsafe {
                self.video_context
                    .VideoProcessorSetStreamColorSpace(&processor, 0, &input_space);
                self.video_context
                    .VideoProcessorSetOutputColorSpace(&processor, &output_space);
            }
            "fallback ID3D11VideoContext color spaces"
        };
        self.output_views.clear();
        self.processor = Some(processor);
        self._processor_enum = Some(processor_enum);
        self.processor_input_size = Some((input_width, input_height));
        if !self.processor_settings_logged {
            tracing::info!("gpu video: auto processing disabled");
            tracing::info!("gpu video: using {color_space_path}");
            self.processor_settings_logged = true;
        }
        self.input_view = None;
        tracing::info!(
            "gpu video: video processor input {input_width}x{input_height} output {}x{}",
            self.client_width,
            self.client_height
        );
        Ok(())
    }

    /// Copies the last video-processor output to CPU memory for a paused GDI frame.
    pub fn snapshot_last_frame(&self) -> Result<Vec<u8>, MediaError> {
        if self.last_presented_backbuffer.is_none() {
            return Err(missing("presented frame for snapshot"));
        }
        let input = self
            .input_view
            .as_ref()
            .map(|(_, view)| view)
            .ok_or_else(|| missing("cached decoder input view for snapshot"))?;
        let processor = self
            .processor
            .as_ref()
            .ok_or_else(|| missing("video processor for snapshot"))?;
        let processor_enum = self
            ._processor_enum
            .as_ref()
            .ok_or_else(|| missing("video processor enumerator for snapshot"))?;
        // Re-blit the retained last decoded surface to the current swapchain
        // buffer. FLIP_DISCARD may discard the contents of a buffer on Present,
        // so taking the snapshot from the current backbuffer is more reliable
        // than reading the buffer that was presented on the previous frame.
        let back_index = self
            .swap_chain
            .cast::<IDXGISwapChain3>()
            .map(|chain| unsafe { chain.GetCurrentBackBufferIndex() })
            .unwrap_or(0);
        let back_buffer: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(back_index) }
            .map_err(context("getting swapchain buffer for snapshot"))?;
        let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let video_device: ID3D11VideoDevice = self
            ._device
            .cast()
            .map_err(context("querying video device for snapshot"))?;
        let mut output_view = None;
        unsafe {
            video_device.CreateVideoProcessorOutputView(
                &back_buffer,
                processor_enum,
                &output_desc,
                Some(&mut output_view),
            )
        }
        .map_err(context("creating snapshot output view"))?;
        let output_view = output_view.ok_or_else(|| missing("snapshot output view"))?;
        let source_rect = RECT {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        };
        let dest_rect = RECT {
            left: 0,
            top: 0,
            right: self.client_width as i32,
            bottom: self.client_height as i32,
        };
        unsafe {
            self.video_context.VideoProcessorSetStreamSourceRect(
                processor,
                0,
                BOOL(1),
                Some(&source_rect),
            );
            self.video_context.VideoProcessorSetStreamDestRect(
                processor,
                0,
                BOOL(1),
                Some(&dest_rect),
            );
        }
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: BOOL(1),
            pInputSurface: ManuallyDrop::new(Some(input.clone())),
            ..Default::default()
        };
        let blit_result = unsafe {
            self.video_context.VideoProcessorBlt(
                processor,
                &output_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        blit_result.map_err(context("rendering paused frame snapshot"))?;
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: self.client_width,
            Height: self.client_height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging = None;
        unsafe {
            self._device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
        }
        .map_err(context("creating frame snapshot staging texture"))?;
        let staging = staging.ok_or_else(|| missing("frame snapshot staging texture"))?;
        unsafe { self.context.CopyResource(&staging, &back_buffer) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(context("mapping frame snapshot"))?;
        let row_bytes = self.client_width as usize * 4;
        let mut bgra = vec![0; row_bytes * self.client_height as usize];
        for row in 0..self.client_height as usize {
            let source = unsafe {
                std::slice::from_raw_parts(
                    (mapped.pData as *const u8).add(row * mapped.RowPitch as usize),
                    row_bytes,
                )
            };
            bgra[row * row_bytes..(row + 1) * row_bytes].copy_from_slice(source);
        }
        unsafe { self.context.Unmap(&staging, 0) };
        Ok(bgra)
    }

    /// Presents a new decoded frame when it is due. D3D11 handles scaling to
    /// the screen-sized render target; no CPU frame buffer is allocated.
    pub fn present_next(&mut self) -> Result<bool, MediaError> {
        if Instant::now() < self.next_due {
            return Ok(false);
        }
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut rewound = false;
        let sample = loop {
            let mut flags = 0u32;
            let mut sample = None;
            unsafe {
                self.reader
                    .ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))
            }
            .map_err(context("decoding video frame"))?;
            if let Some(sample) = sample {
                break sample;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if rewound {
                    return Err(missing("frames in video"));
                }
                rewound = true;
                // Release the decoder surface held by the cached processor view
                // before Media Foundation reuses or rotates its pool on seek.
                self.input_view = None;
                unsafe {
                    self.reader
                        .SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(0i64))
                }
                .map_err(context("rewinding video"))?;
            }
        };

        let buffer: IMFDXGIBuffer = unsafe { sample.GetBufferByIndex(0) }
            .and_then(|buffer| buffer.cast())
            .map_err(context("getting GPU frame"))?;
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe {
            buffer.GetResource(
                &ID3D11Texture2D::IID,
                std::ptr::from_mut(&mut texture).cast(),
            )
        }
        .map_err(context("getting GPU texture"))?;
        let texture = texture.ok_or_else(|| missing("GPU texture"))?;
        let subresource = unsafe { buffer.GetSubresourceIndex() }
            .map_err(context("reading decoder texture slice"))?;
        let mut texture_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut texture_desc) };
        if texture_desc.Format != DXGI_FORMAT_NV12 {
            return Err(MediaError::Foundation(format!(
                "decoder returned {:?}; expected NV12",
                texture_desc.Format
            )));
        }
        if !self.decoder_texture_logged {
            tracing::info!(
                "gpu video: decoder texture format={:?} visible={}x{} padded={}x{} array_size={} subresource={subresource}",
                texture_desc.Format,
                self.width,
                self.height,
                texture_desc.Width,
                texture_desc.Height,
                texture_desc.ArraySize
            );
            self.decoder_texture_logged = true;
        }
        self.ensure_processor(texture_desc.Width, texture_desc.Height)?;
        let processor_enum = self
            ._processor_enum
            .as_ref()
            .ok_or_else(|| missing("video processor enumerator"))?;
        let processor = self
            .processor
            .as_ref()
            .ok_or_else(|| missing("video processor"))?;
        let back_index = self
            .swap_chain
            .cast::<IDXGISwapChain3>()
            .map(|chain| unsafe { chain.GetCurrentBackBufferIndex() })
            .unwrap_or(0);
        let back_buffer: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(back_index) }
            .map_err(context("getting swapchain buffer"))?;
        if !self.output_views.contains_key(&back_index) {
            let video_device: ID3D11VideoDevice = self
                ._device
                .cast()
                .map_err(context("querying video device for output view"))?;
            let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut view = None;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &back_buffer,
                    processor_enum,
                    &output_desc,
                    Some(&mut view),
                )
            }
            .map_err(context("creating swapchain video processor output view"))?;
            self.output_views.insert(
                back_index,
                view.ok_or_else(|| missing("swapchain video processor output view"))?,
            );
        }
        let output_view = self
            .output_views
            .get(&back_index)
            .ok_or_else(|| missing("cached swapchain output view"))?;
        let mip_levels = texture_desc.MipLevels.max(1);
        let array_slice = subresource / mip_levels;
        let mip_slice = subresource % mip_levels;
        if array_slice >= texture_desc.ArraySize {
            return Err(MediaError::Foundation(format!(
                "decoder subresource {subresource} outside texture array ({})",
                texture_desc.ArraySize
            )));
        }
        let raw = Interface::as_raw(&texture) as usize;
        let key = (raw, subresource);
        if self.input_view.as_ref().map(|(cached_key, _)| *cached_key) != Some(key) {
            // A processor input view retains its decoder texture. Keep only the
            // current one so old frames do not pin the entire decoder surface pool.
            self.input_view = None;
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: mip_slice,
                        ArraySlice: array_slice,
                    },
                },
            };
            let video_device: ID3D11VideoDevice = self
                ._device
                .cast()
                .map_err(context("querying video device for input view"))?;
            let mut view = None;
            unsafe {
                video_device.CreateVideoProcessorInputView(
                    &texture,
                    processor_enum,
                    &desc,
                    Some(&mut view),
                )
            }
            .map_err(context("creating NV12 input view"))?;
            self.input_view = Some((
                key,
                view.ok_or_else(|| missing("video processor input view"))?,
            ));
        }
        let input = self
            .input_view
            .as_ref()
            .filter(|(cached_key, _)| *cached_key == key)
            .map(|(_, view)| view)
            .ok_or_else(|| missing("cached video processor input view"))?;
        let source_rect = RECT {
            left: 0,
            top: 0,
            right: self.width.min(texture_desc.Width) as i32,
            bottom: self.height.min(texture_desc.Height) as i32,
        };
        let dest_rect = RECT {
            left: 0,
            top: 0,
            right: self.client_width as i32,
            bottom: self.client_height as i32,
        };
        unsafe {
            self.video_context.VideoProcessorSetStreamSourceRect(
                processor,
                0,
                BOOL(1),
                Some(&source_rect),
            );
            self.video_context.VideoProcessorSetStreamDestRect(
                processor,
                0,
                BOOL(1),
                Some(&dest_rect),
            );
        }
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: BOOL(1),
            pInputSurface: ManuallyDrop::new(Some(input.clone())),
            ..Default::default()
        };
        let blit_result = unsafe {
            self.video_context.VideoProcessorBlt(
                processor,
                output_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        blit_result.map_err(context("scaling NV12 frame"))?;

        unsafe {
            self.swap_chain
                .Present(0, DXGI_PRESENT(0))
                .ok()
                .map_err(context("presenting video frame"))?;
        }
        self.last_presented_backbuffer = Some(back_index);

        let delay = unsafe { sample.GetSampleDuration() }
            .ok()
            .and_then(|ticks| u64::try_from(ticks).ok())
            .filter(|&ticks| ticks > 0)
            .map_or(Duration::from_millis(33), |ticks| {
                Duration::from_nanos(ticks.saturating_mul(100))
            });
        let now = Instant::now();
        let base = if now.saturating_duration_since(self.next_due) < Duration::from_millis(100) {
            self.next_due
        } else {
            now
        };
        self.next_due = base + delay;
        Ok(true)
    }
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext), MediaError> {
    let mut device = None;
    let mut device_context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut device_context),
        )
    }
    .map_err(context("creating D3D11 device"))?;
    let device = device.ok_or_else(|| missing("D3D11 device"))?;
    let device_context = device_context.ok_or_else(|| missing("D3D11 context"))?;
    let dxgi_device: IDXGIDevice = device.cast().map_err(context("getting DXGI device"))?;
    let adapter: IDXGIAdapter =
        unsafe { dxgi_device.GetAdapter() }.map_err(context("getting D3D11 adapter"))?;
    let description: DXGI_ADAPTER_DESC =
        unsafe { adapter.GetDesc() }.map_err(context("reading adapter description"))?;
    let end = description
        .Description
        .iter()
        .position(|&character| character == 0)
        .unwrap_or(description.Description.len());
    tracing::info!(
        "gpu video: adapter {} dedicated_memory={} MiB",
        String::from_utf16_lossy(&description.Description[..end]),
        description.DedicatedVideoMemory / (1024 * 1024),
    );
    let multithread: ID3D11Multithread = device.cast().map_err(context("multithreading"))?;
    let _ = unsafe { multithread.SetMultithreadProtected(true) };
    Ok((device, device_context))
}

fn create_manager(device: &ID3D11Device) -> Result<IMFDXGIDeviceManager, MediaError> {
    let mut token = 0;
    let mut manager = None;
    unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }
        .map_err(context("creating device manager"))?;
    let manager = manager.ok_or_else(|| missing("device manager"))?;
    unsafe { manager.ResetDevice(device, token) }.map_err(context("sharing D3D11 device"))?;
    Ok(manager)
}

fn create_reader(
    path: &Path,
    manager: &IMFDXGIDeviceManager,
) -> Result<(IMFSourceReader, u32, u32, VideoColorInfo), MediaError> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2).map_err(context("reader attributes"))?;
        let attributes = attributes.ok_or_else(|| missing("reader attributes"))?;
        attributes
            .SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, manager)
            .map_err(context("setting D3D device manager"))?;
        attributes
            .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
            .map_err(context("enabling hardware transforms"))?;
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attributes)
            .map_err(context("opening video"))?;
        let media_type = MFCreateMediaType().map_err(context("creating NV12 media type"))?;
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(context("setting video major type"))?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
            .map_err(context("requesting NV12 output"))?;
        if let Err(error) = reader.SetCurrentMediaType(stream, None, &media_type) {
            tracing::warn!(
                "gpu video: direct hardware NV12 negotiation failed; using CPU fallback: {error}"
            );
            return Err(context("configuring direct NV12 decoder output")(error));
        }
        let current = reader
            .GetCurrentMediaType(stream)
            .map_err(context("reading negotiated decoder output"))?;
        let subtype = current
            .GetGUID(&MF_MT_SUBTYPE)
            .map_err(context("reading negotiated subtype"))?;
        let size = current
            .GetUINT64(&MF_MT_FRAME_SIZE)
            .map_err(context("reading negotiated dimensions"))?;
        let width = (size >> 32) as u32;
        let height = size as u32;
        tracing::info!(
            "gpu video: decoder output subtype={subtype:?} {width}x{height} (requested NV12)"
        );
        if width == 0 || height == 0 {
            return Err(MediaError::Foundation(
                "decoder returned empty dimensions".into(),
            ));
        }
        let fallback_matrix = if width >= 720 || height >= 720 {
            YuvMatrix::Bt709
        } else {
            YuvMatrix::Bt601
        };
        // MFVideoTransferMatrix_BT709 is 1 and BT601 is 2 in the Windows SDK.
        let matrix = match current.GetUINT32(&MF_MT_YUV_MATRIX).ok() {
            Some(value) if value == MFVideoTransferMatrix_BT709.0 as u32 => YuvMatrix::Bt709,
            Some(value) if value == MFVideoTransferMatrix_BT601.0 as u32 => YuvMatrix::Bt601,
            _ => fallback_matrix,
        };
        let range = match current.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok() {
            Some(1) => NominalRange::Full,
            Some(2) => NominalRange::Limited,
            _ => NominalRange::Limited,
        };
        let color_info = VideoColorInfo { matrix, range };
        let (_, input_name) = color_info.dxgi_input_space();
        tracing::info!(
            "gpu video: color input={input_name} matrix={} range={} output=RGB_FULL",
            matrix.name(),
            range.name()
        );

        let transfer = current.GetUINT32(&MF_MT_TRANSFER_FUNCTION).ok();
        let primaries = current.GetUINT32(&MF_MT_VIDEO_PRIMARIES).ok();
        let p010 = subtype == MFVideoFormat_P010;
        let hdr_transfer = matches!(
            transfer,
            Some(value)
                if value == MFVideoTransFunc_2084.0 as u32
                    || value == MFVideoTransFunc_HLG.0 as u32
        );
        let hdr_primaries = primaries == Some(MFVideoPrimaries_BT2020.0 as u32);
        if p010 || hdr_transfer || hdr_primaries {
            tracing::warn!(
                "gpu video: HDR/P010 output detected (subtype={subtype:?}, transfer={transfer:?}, primaries={primaries:?}); the GPU pipeline only supports 8-bit NV12 SDR"
            );
            return Err(MediaError::Foundation(
                "P010/HDR decoder output is unsupported by the NV12 SDR GPU pipeline".into(),
            ));
        }
        if subtype != MFVideoFormat_NV12 {
            tracing::warn!(
                "gpu video: decoder negotiated {subtype:?} instead of NV12; using CPU fallback"
            );
            return Err(MediaError::Foundation(format!(
                "decoder negotiated {subtype:?}; direct NV12 output is required"
            )));
        }
        Ok((reader, width, height, color_info))
    }
}

fn create_swap_chain(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Result<(IDXGISwapChain1, &'static str, u32), MediaError> {
    let factory: IDXGIFactory2 = device
        .cast::<IDXGIDevice>()
        .and_then(|device| unsafe { device.GetAdapter() })
        .and_then(|adapter| unsafe { adapter.GetParent() })
        .map_err(context("finding DXGI factory"))?;
    let base = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        Scaling: DXGI_SCALING_STRETCH,
        ..Default::default()
    };
    let flip = DXGI_SWAP_CHAIN_DESC1 {
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..base
    };
    match unsafe { factory.CreateSwapChainForHwnd(device, hwnd, &flip, None, None) } {
        Ok(chain) => Ok((chain, "FLIP_DISCARD", 2)),
        Err(flip_error) => {
            tracing::debug!(%flip_error, "flip swapchain unavailable; trying discard");
            let discard = DXGI_SWAP_CHAIN_DESC1 {
                BufferCount: 1,
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                ..base
            };
            let chain =
                unsafe { factory.CreateSwapChainForHwnd(device, hwnd, &discard, None, None) }
                    .map_err(context("creating flip or discard swapchain"))?;
            Ok((chain, "DISCARD", 1))
        }
    }
}
