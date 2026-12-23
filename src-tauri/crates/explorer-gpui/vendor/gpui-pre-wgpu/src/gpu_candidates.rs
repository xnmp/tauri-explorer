// explorer-gpui patch: the choice of GPU, off the main thread at start-up.
use crate::{WgpuContext, WgpuSurfaceConfig};
use anyhow::Context as _;
use gpui_util::ResultExt;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::thread::JoinHandle;
use wgpu::wgt::WgpuHasDisplayHandle;

#[derive(Clone, Copy)]
pub struct CompositorGpuHint {
    pub vendor_id: u32,
    pub device_id: u32,
}

/// The GPU work of the first window that needs no window, on its own thread: loading the
/// drivers, opening the device and compiling the pipelines. It takes most of a launch, and
/// the app builds its window meanwhile.
pub struct WarmGpu(JoinHandle<GpuCandidates>);

impl WarmGpu {
    /// `display` must stay valid while the returned value or its thread lives, so it owns its
    /// connection. Without one OpenGL, which needs it, waits for the window.
    pub fn start(
        display: Option<Box<dyn WgpuHasDisplayHandle>>,
        compositor_gpu: impl FnOnce() -> Option<CompositorGpuHint> + Send + 'static,
    ) -> Option<Self> {
        std::thread::Builder::new()
            .name("gpu-startup".into())
            .spawn(move || {
                let mut candidates = GpuCandidates::load(compositor_gpu());
                if let Some(display) = display.filter(|_| candidates.gl_could_win()) {
                    // The best Vulkan adapter usually stays the best, so its device
                    // need not wait for OpenGL.
                    std::thread::scope(|scope| {
                        let gl = scope.spawn(|| load_gl(display));
                        candidates.prepare_first();
                        candidates.add_gl(gl.join().ok());
                    });
                }
                candidates.prepare_first();
                candidates
            })
            .log_err()
            .map(Self)
    }

    pub(crate) fn finish(self) -> Option<GpuCandidates> {
        self.0
            .join()
            .map_err(|_| log::error!("GPU start-up thread panicked, starting over"))
            .ok()
    }
}

struct Candidate {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    /// Its device, when opened ahead of the window.
    context: Option<anyhow::Result<WgpuContext>>,
}

/// The adapters a window could use, best first.
pub(crate) struct GpuCandidates {
    pub(crate) compositor_gpu: Option<CompositorGpuHint>,
    device_id_filter: Option<u32>,
    adapters: Vec<Candidate>,
    gl_loaded: bool,
}

impl GpuCandidates {
    pub(crate) fn load(compositor_gpu: Option<CompositorGpuHint>) -> Self {
        let mut candidates = Self {
            compositor_gpu,
            device_id_filter: device_id_filter(),
            adapters: Vec::new(),
            gl_loaded: false,
        };
        candidates.add(WgpuContext::instance(wgpu::Backends::VULKAN, None));
        candidates
    }

    fn add(&mut self, instance: wgpu::Instance) {
        let adapters = gpui::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        self.adapters
            .extend(adapters.into_iter().map(|adapter| Candidate {
                instance: instance.clone(),
                adapter,
                context: None,
            }));
        let (filter, hint) = (self.device_id_filter, self.compositor_gpu);
        self.adapters
            .sort_by_key(|c| AdapterRank::of(&c.adapter.get_info(), filter, hint));
        log::info!("Found {} GPU adapter(s):", self.adapters.len());
        for candidate in &self.adapters {
            let info = candidate.adapter.get_info();
            log::info!(
                "  - {} (vendor={:#06x}, device={:#06x}, backend={:?}, type={:?})",
                info.name,
                info.vendor,
                info.device,
                info.backend,
                info.device_type,
            );
        }
    }

    /// Loading OpenGL costs as much as loading Vulkan, so it is left out while no OpenGL
    /// adapter could rank above the best one known.
    fn gl_could_win(&self) -> bool {
        !self.gl_loaded
            && !self.adapters.first().is_some_and(|best| {
                AdapterRank::of(
                    &best.adapter.get_info(),
                    self.device_id_filter,
                    self.compositor_gpu,
                )
                .beats_any_gl()
            })
    }

    /// `None` when loading it panicked: the window goes on without it.
    fn add_gl(&mut self, gl: Option<wgpu::Instance>) {
        self.gl_loaded = true;
        if let Some(gl) = gl {
            self.add(gl);
        }
    }

    fn prepare_first(&mut self) {
        let Some(best) = self.adapters.first_mut() else {
            return;
        };
        let context = best.context.get_or_insert_with(|| {
            WgpuContext::for_adapter(best.instance.clone(), best.adapter.clone())
        });
        if let Ok(context) = context {
            // The format `surface_configuration` prefers; another is compiled when it is known.
            context.pipelines(wgpu::TextureFormat::Bgra8Unorm);
        }
    }

    /// The first adapter whose device can draw to `window`, and the window's surface,
    /// configured.
    pub(crate) fn select<W>(
        mut self,
        window: &W,
        config: &WgpuSurfaceConfig,
        reject_software: bool,
    ) -> anyhow::Result<(WgpuContext, wgpu::Surface<'static>)>
    where
        W: HasWindowHandle + HasDisplayHandle + std::fmt::Debug + Send + Sync + Clone + 'static,
    {
        loop {
            if self.gl_could_win() {
                self.add_gl(Some(load_gl(Box::new(window.clone()))));
            }
            if self.adapters.is_empty() {
                anyhow::bail!("No GPU adapter found that can configure the display surface");
            }
            let candidate = self.adapters.remove(0);
            let info = candidate.adapter.get_info();
            if reject_software && info.device_type == wgpu::DeviceType::Cpu {
                log::info!(
                    "Skipping software renderer: {} ({:?})",
                    info.name,
                    info.backend
                );
                continue;
            }
            match candidate.open(window, config) {
                Ok(selected) => return Ok(selected),
                Err(error) => log::info!(
                    "  Adapter {} ({:?}) failed: {error:#}, trying next...",
                    info.name,
                    info.backend,
                ),
            }
        }
    }
}

impl Candidate {
    fn open(
        self,
        window: &(impl HasWindowHandle + HasDisplayHandle),
        config: &WgpuSurfaceConfig,
    ) -> anyhow::Result<(WgpuContext, wgpu::Surface<'static>)> {
        let surface = create_surface(&self.instance, window)?;
        let context = self
            .context
            .unwrap_or_else(|| WgpuContext::for_adapter(self.instance, self.adapter))?;
        context.configure_surface(&surface, config)?;
        Ok((context, surface))
    }
}

fn load_gl(display: Box<dyn WgpuHasDisplayHandle>) -> wgpu::Instance {
    WgpuContext::instance(wgpu::Backends::GL, Some(display))
}

/// `window` must outlive the surface.
pub(crate) fn create_surface(
    instance: &wgpu::Instance,
    window: &(impl HasWindowHandle + HasDisplayHandle),
) -> anyhow::Result<wgpu::Surface<'static>> {
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: Some(window.display_handle()?.as_raw()),
        raw_window_handle: window.window_handle()?.as_raw(),
    };
    // Safety: the caller guarantees that the handles are valid for the surface's lifetime.
    // In practice the RawWindow is created from the native window's handles and the surface
    // is dropped before the window.
    unsafe { instance.create_surface_unsafe(target) }.context("Failed to create surface")
}

/// An adapter's place in the order they are tried; lower is better. Fields, highest first:
///
/// 1. ZED_DEVICE_ID match — explicit user override
/// 2. Compositor GPU match — the GPU the display server is rendering on
/// 3. Device type (Discrete > Integrated > Other > Virtual > Cpu).
///    "Other" ranks above "Virtual" because OpenGL seems to count as "Other".
/// 4. Backend — prefer Vulkan/Metal/Dx12 over GL/etc.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct AdapterRank {
    user_override: u8,
    compositor_match: u8,
    device_type: u8,
    backend: u8,
}

impl AdapterRank {
    pub(crate) fn of(
        info: &wgpu::AdapterInfo,
        device_id_filter: Option<u32>,
        compositor_gpu: Option<CompositorGpuHint>,
    ) -> Self {
        // Backends like OpenGL report device=0 for all adapters, so
        // device-based matching is only meaningful when non-zero.
        let known = info.device != 0;
        let user_override = known && device_id_filter == Some(info.device);
        let compositor_match = known
            && compositor_gpu
                .is_some_and(|gpu| gpu.vendor_id == info.vendor && gpu.device_id == info.device);
        Self {
            user_override: !user_override as u8,
            compositor_match: !compositor_match as u8,
            device_type: match info.device_type {
                wgpu::DeviceType::DiscreteGpu => 0,
                wgpu::DeviceType::IntegratedGpu => 1,
                wgpu::DeviceType::Other => 2,
                wgpu::DeviceType::VirtualGpu => 3,
                wgpu::DeviceType::Cpu => 4,
            },
            backend: match info.backend {
                wgpu::Backend::Vulkan | wgpu::Backend::Metal | wgpu::Backend::Dx12 => 0,
                _ => 1,
            },
        }
    }

    /// Whether this ranks above every adapter OpenGL could report: those match no device ID,
    /// and wgpu calls none of them discrete.
    fn beats_any_gl(self) -> bool {
        self < Self {
            user_override: 1,
            compositor_match: 1,
            device_type: 1,
            backend: 1,
        }
    }
}

pub(crate) fn device_id_filter() -> Option<u32> {
    match std::env::var("ZED_DEVICE_ID") {
        Ok(value) => parse_pci_id(&value)
            .context("Failed to parse device ID from `ZED_DEVICE_ID` environment variable")
            .log_err(),
        Err(std::env::VarError::NotPresent) => None,
        error => {
            error
                .context("Failed to read value of `ZED_DEVICE_ID` environment variable")
                .log_err();
            None
        }
    }
}

fn parse_pci_id(id: &str) -> anyhow::Result<u32> {
    let mut id = id.trim();

    if id.starts_with("0x") || id.starts_with("0X") {
        id = &id[2..];
    }
    let is_hex_string = id.chars().all(|c| c.is_ascii_hexdigit());
    let is_4_chars = id.len() == 4;
    anyhow::ensure!(
        is_4_chars && is_hex_string,
        "Expected a 4 digit PCI ID in hexadecimal format"
    );

    u32::from_str_radix(id, 16).context("parsing PCI ID as hex")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{Backend, DeviceType};

    fn rank(device_type: DeviceType, backend: Backend, device: u32) -> AdapterRank {
        let info = wgpu::AdapterInfo {
            vendor: 0x8086,
            device,
            ..wgpu::AdapterInfo::new(device_type, backend)
        };
        let compositor = CompositorGpuHint {
            vendor_id: 0x8086,
            device_id: 0x46a6,
        };
        AdapterRank::of(&info, Some(0x1111), Some(compositor))
    }

    #[test]
    fn opengl_is_left_out_only_when_it_cannot_win() {
        use DeviceType::*;
        for (device_type, device, settled) in [
            (DiscreteGpu, 0x2222, true),
            (IntegratedGpu, 0x46a6, true),
            (Cpu, 0x1111, true),
            (IntegratedGpu, 0x2222, true),
            (VirtualGpu, 0x2222, false),
            (Cpu, 0x2222, false),
        ] {
            let vulkan = rank(device_type, Backend::Vulkan, device);
            let outranked = [IntegratedGpu, Other, Cpu]
                .into_iter()
                .any(|gl| rank(gl, Backend::Gl, 0) < vulkan);
            assert_eq!(
                vulkan.beats_any_gl(),
                settled,
                "{device_type:?} {device:#x}"
            );
            assert_eq!(outranked, !settled, "{device_type:?} {device:#x}");
        }
    }

    #[test]
    fn an_override_then_the_compositors_gpu_come_first() {
        use DeviceType::*;
        let mut ranks = [
            rank(Cpu, Backend::Vulkan, 0x3333),
            rank(DiscreteGpu, Backend::Gl, 0),
            rank(DiscreteGpu, Backend::Vulkan, 0x2222),
            rank(IntegratedGpu, Backend::Vulkan, 0x46a6),
            rank(IntegratedGpu, Backend::Vulkan, 0x1111),
        ];
        ranks.sort();
        assert_eq!(
            ranks,
            [
                rank(IntegratedGpu, Backend::Vulkan, 0x1111),
                rank(IntegratedGpu, Backend::Vulkan, 0x46a6),
                rank(DiscreteGpu, Backend::Vulkan, 0x2222),
                rank(DiscreteGpu, Backend::Gl, 0),
                rank(Cpu, Backend::Vulkan, 0x3333),
            ]
        );
    }

    #[test]
    fn test_parse_device_id() {
        assert!(parse_pci_id("0xABCD").is_ok());
        assert!(parse_pci_id("ABCD").is_ok());
        assert!(parse_pci_id("abcd").is_ok());
        assert!(parse_pci_id("1234").is_ok());
        assert!(parse_pci_id("123").is_err());
        assert_eq!(
            parse_pci_id(&format!("{:x}", 0x1234)).unwrap(),
            parse_pci_id(&format!("{:X}", 0x1234)).unwrap(),
        );

        assert_eq!(
            parse_pci_id(&format!("{:#x}", 0x1234)).unwrap(),
            parse_pci_id(&format!("{:#X}", 0x1234)).unwrap(),
        );
    }
}
