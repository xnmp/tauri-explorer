//! explorer-gpui patch (#2313): the GPU work of the first window that needs no window, on its
//! own thread while the app starts.
use std::thread::JoinHandle;

use anyhow::{Context as _, Result, anyhow};
use gpui_util::ResultExt;

use crate::{DirectXDevices, DirectXRenderPipelines};

pub(crate) struct WarmGpu(JoinHandle<Result<(DirectXDevices, DirectXRenderPipelines)>>);

impl WarmGpu {
    /// `None` when no thread could be started: the devices are then created where they are used.
    pub(crate) fn start() -> Option<Self> {
        std::thread::Builder::new()
            .name("gpu-startup".to_owned())
            .spawn(|| {
                let devices = DirectXDevices::new().context("Creating DirectX devices")?;
                let pipelines = DirectXRenderPipelines::new(&devices.device)
                    .context("Creating DirectX render pipelines")?;
                Ok((devices, pipelines))
            })
            .log_err()
            .map(Self)
    }

    /// The devices, and the first window's pipelines: they hold its instance buffers, so no
    /// other window can use them.
    pub(crate) fn finish(self) -> Result<(DirectXDevices, DirectXRenderPipelines)> {
        self.0
            .join()
            .map_err(|_| anyhow!("the GPU start-up thread panicked"))?
    }
}
