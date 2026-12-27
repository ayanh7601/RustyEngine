//! Desktop backend contract. Platform-independent, so it builds and tests anywhere.

pub mod windows;

/// Raw window handle value. Zero means "no window".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Hwnd(pub isize);

impl Hwnd {
    pub fn is_null(self) -> bool {
        self.0 == 0
    }
}

/// Opaque handle to a wallpaper surface. The surface layer creates and owns the
/// window; the backend only borrows the handle and never destroys it.
#[derive(Debug)]
pub struct SurfaceHandle(Hwnd);

impl SurfaceHandle {
    pub fn from_raw(hwnd: Hwnd) -> Self {
        Self(hwnd)
    }

    pub fn hwnd(&self) -> Hwnd {
        self.0
    }
}

/// Opaque monitor identity, e.g. DeviceId. Enumeration belongs to DisplayManager.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct MonitorId(pub String);

/// Result of layout detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Classic,
    Raised,
    Unknown,
}

/// Shell window tree discovered at a point in time.
#[derive(Debug, Clone)]
pub struct ShellTree {
    pub progman: Hwnd,
    pub def_view: Hwnd,
    pub worker_w: Hwnd,
    pub layout: Layout,
    /// Derived by discovery: false when WorkerW is a Progman child, true when
    /// it is a top-level sibling of the DefView host. Ignored for `Classic`.
    pub is_worker_w_parent: bool,
}

/// Result of an attach attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachOutcome {
    /// Parent set and z-order verified (or no z-order check applies).
    Attached,
    /// Parent set; the z-order was wrong and the repair call succeeded. The
    /// order is not re-read afterwards.
    AttachedButZOrderWrong,
    /// Parent set, but the repair call failed: the z-order is still wrong.
    AttachedButZOrderUnrepaired,
    /// A Win32 mutation failed (normally SetParent). The surface is retained.
    AttachFailed,
    /// Progman / DefView / WorkerW missing, or the layout is unknown.
    DiscoveryFailed,
}

pub trait DesktopBackend {
    type Error: std::error::Error + Send + Sync;

    /// Detect the current layout. Pure inspection, no mutation.
    fn detect_layout(&self) -> Result<Layout, Self::Error>;

    /// Discover the shell window tree for the current layout.
    fn discover_shell(&self) -> Result<ShellTree, Self::Error>;

    /// Attach a surface using the mode implied by `shell.layout`.
    fn attach(&self, surface: &SurfaceHandle, shell: &ShellTree) -> AttachOutcome;

    /// EnsureWorkerWZOrder equivalent. Does nothing outside the raised,
    /// non-WorkerW-parent layout. Otherwise repairs the z-order if WorkerW is
    /// not Progman's last descendant; `Err` only if the repair call fails.
    fn ensure_worker_w_z_order(&self, shell: &ShellTree) -> Result<(), Self::Error>;
}
