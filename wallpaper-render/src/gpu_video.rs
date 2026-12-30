//! Video playback that keeps frames on the GPU: D3D11 decode and present.

use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory2, IDXGISwapChain1,
    DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::media::MediaError;

/// Declared last in `GpuVideo`, so every COM object is released first.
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

pub struct GpuVideo {
    reader: IMFSourceReader,
    swap_chain: IDXGISwapChain1,
    context: ID3D11DeviceContext,
    _device: ID3D11Device,
    _manager: IMFDXGIDeviceManager,
    width: u32,
    height: u32,
    next_due: Instant,
    _runtime: Runtime,
}

impl GpuVideo {
    /// Opens `path` and shows its first frame in the window `hwnd`. Any error
    /// means the caller should use the CPU decoder instead.
    pub fn open(hwnd: isize, path: &Path) -> Result<Self, MediaError> {
        let runtime = Runtime::start()?;
        let (device, context_) = create_device()?;
        let manager = create_manager(&device)?;
        let (reader, width, height) = create_reader(path, &manager)?;
        let swap_chain = create_swap_chain(&device, HWND(hwnd as *mut _), width, height)?;
        let mut video = Self {
            reader,
            swap_chain,
            context: context_,
            _device: device,
            _manager: manager,
            width,
            height,
            next_due: Instant::now(),
            _runtime: runtime,
        };
        video.present_next()?;
        Ok(video)
    }

    /// How long the caller can sleep before the next frame is due.
    pub fn until_due(&self) -> Duration {
        self.next_due.saturating_duration_since(Instant::now())
    }

    /// Presents the next frame if it is due. Returns whether it presented one.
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
                // Seek rather than reopen, to loop without a hitch.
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
        let index = unsafe { buffer.GetSubresourceIndex() }.map_err(context("frame index"))?;
        let target: ID3D11Texture2D =
            unsafe { self.swap_chain.GetBuffer(0) }.map_err(context("getting back buffer"))?;
        // Decoder textures can be padded (1088 rows for 1080p).
        let area = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: self.width,
            bottom: self.height,
            back: 1,
        };
        unsafe {
            self.context
                .CopySubresourceRegion(&target, 0, 0, 0, 0, &texture, index, Some(&area));
            self.swap_chain
                .Present(0, DXGI_PRESENT(0))
                .ok()
                .map_err(context("presenting video frame"))?;
        }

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
    let (adapter, description) = select_adapter()?;
    let d3d_adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter = adapter
        .cast()
        .map_err(context("using selected DXGI adapter"))?;
    let name_end = description
        .Description
        .iter()
        .position(|&character| character == 0)
        .unwrap_or(description.Description.len());
    tracing::info!(
        adapter = %String::from_utf16_lossy(&description.Description[..name_end]),
        dedicated_video_memory_mb = description.DedicatedVideoMemory / (1024 * 1024),
        "selected D3D11 video adapter"
    );
    let mut device = None;
    let mut device_context = None;
    unsafe {
        D3D11CreateDevice(
            Some(&d3d_adapter),
            D3D_DRIVER_TYPE_UNKNOWN,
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
    // Media Foundation uses the device from its own threads.
    let multithread: ID3D11Multithread = device.cast().map_err(context("multithreading"))?;
    let _ = unsafe { multithread.SetMultithreadProtected(true) };
    Ok((device, device_context))
}

fn select_adapter() -> Result<(IDXGIAdapter1, DXGI_ADAPTER_DESC1), MediaError> {
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(context("creating DXGI factory"))?;
    let mut first_hardware = None;
    let mut best_discrete: Option<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> = None;
    let mut index = 0;
    loop {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(_) => break,
        };
        index += 1;
        let description =
            unsafe { adapter.GetDesc1() }.map_err(context("reading DXGI adapter description"))?;
        if description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        if first_hardware.is_none() {
            first_hardware = Some((adapter.clone(), description));
        }
        if description.DedicatedVideoMemory > 0
            && best_discrete.as_ref().is_none_or(|(_, current)| {
                description.DedicatedVideoMemory > current.DedicatedVideoMemory
            })
        {
            best_discrete = Some((adapter, description));
        }
    }
    best_discrete
        .or(first_hardware)
        .ok_or_else(|| missing("non-software DXGI adapter"))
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
) -> Result<(IMFSourceReader, u32, u32), MediaError> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 3).map_err(context("reader attributes"))?;
        let attributes = attributes.ok_or_else(|| missing("reader attributes"))?;
        attributes
            .SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, manager)
            .map_err(context("setting device manager"))?;
        attributes
            .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
            .map_err(context("enabling video processing"))?;
        attributes
            .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
            .map_err(context("enabling hardware transforms"))?;
        let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attributes)
            .map_err(context("opening video"))?;
        let media_type = MFCreateMediaType().map_err(context("video output type"))?;
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(context("video major type"))?;
        // ARGB32 matches the swap chain format, so frames can be copied as is.
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)
            .map_err(context("video subtype"))?;
        reader
            .SetCurrentMediaType(stream, None, &media_type)
            .map_err(context("configuring GPU decoder"))?;
        let size = reader
            .GetCurrentMediaType(stream)
            .and_then(|current| current.GetUINT64(&MF_MT_FRAME_SIZE))
            .map_err(context("reading video dimensions"))?;
        Ok((reader, (size >> 32) as u32, size as u32))
    }
}

/// A blit-model swap chain draws into the same surface GDI does, which the
/// layered wallpaper window already shows, and leaves GDI usable as a fallback.
fn create_swap_chain(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Result<IDXGISwapChain1, MediaError> {
    let description = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 1,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        ..Default::default()
    };
    unsafe {
        let factory: IDXGIFactory2 = device
            .cast::<IDXGIDevice>()
            .and_then(|device| device.GetAdapter())
            .and_then(|adapter| adapter.GetParent())
            .map_err(context("finding DXGI factory"))?;
        factory
            .CreateSwapChainForHwnd(device, hwnd, &description, None, None)
            .map_err(context("creating swap chain"))
    }
}
