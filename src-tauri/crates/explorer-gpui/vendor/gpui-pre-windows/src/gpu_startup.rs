//! explorer-gpui patch (#2313): a graphics card's driver can take longer to open than the rest of
//! the launch, so the first frame is drawn in software (WARP) and the windows move to the card
//! once it is open.
//!
//! The card is opened only after a frame is on screen: opening it holds locks that loading the
//! software renderer, or anything else, would wait for.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

use anyhow::{Context as _, Result, anyhow};
use gpui_util::ResultExt;

use crate::{DirectXDevices, DirectXRenderPipelines};

/// What new windows draw with, and what open ones move to; shared by the platform and its windows.
pub(crate) struct Gpu {
    pub(crate) devices: DirectXDevices,
    /// Made with the devices, for the first window to use them: pipelines hold a window's
    /// instance buffers, so no other window can.
    pub(crate) pipelines: Option<DirectXRenderPipelines>,
    /// Set by the first window to show a frame.
    pub(crate) frame_shown: Arc<AtomicBool>,
}

type Opened = (DirectXDevices, DirectXRenderPipelines);

/// Devices being created on their own thread.
pub(crate) struct GpuStartup(JoinHandle<Result<Opened>>);

impl GpuStartup {
    /// `None` when no thread could be started.
    pub(crate) fn start(open: fn() -> Result<DirectXDevices>) -> Option<Self> {
        std::thread::Builder::new()
            .name("gpu-startup".to_owned())
            .spawn(move || {
                let devices = open().context("Creating DirectX devices")?;
                let pipelines = DirectXRenderPipelines::new(&devices.device)
                    .context("Creating DirectX render pipelines")?;
                Ok((devices, pipelines))
            })
            .log_err()
            .map(Self)
    }

    pub(crate) fn finish(self) -> Result<Opened> {
        self.0
            .join()
            .map_err(|_| anyhow!("the GPU start-up thread panicked"))?
    }
}

/// The move from software to the graphics card, polled by the vsync thread, which owns every
/// change of devices.
pub(crate) enum GpuUpgrade {
    AwaitingFrame(Arc<AtomicBool>),
    Opening(GpuStartup),
    Done,
}

impl GpuUpgrade {
    /// The card's devices, once. Without a card that opens, the app stays on software.
    pub(crate) fn poll(&mut self) -> Option<Opened> {
        match self {
            Self::AwaitingFrame(shown) if shown.load(Ordering::Acquire) => {
                *self = GpuStartup::start(DirectXDevices::new).map_or(Self::Done, Self::Opening);
                None
            }
            Self::Opening(startup) if startup.0.is_finished() => {
                let Self::Opening(startup) = std::mem::replace(self, Self::Done) else {
                    return None;
                };
                startup.finish().log_err()
            }
            _ => None,
        }
    }
}
