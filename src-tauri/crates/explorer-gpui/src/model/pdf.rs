//! The PDF preview's two ports to the platform (`api/pdf-preview.ts`):
//! reading a document's bytes (bounded, `files::pdf_preview::read_pdf_bytes`)
//! and opening a link from it in the default handler
//! (`files::pdf_preview::open_pdf_link`, which checks the scheme again).
//! The bytes are parsed and drawn only in the out-of-process helper
//! (`model::pdf_raster`); the shell never parses a document.
//!
//! `AppState` holds one of each. The reader is the platform's everywhere,
//! since a read changes nothing; the link opener refuses until `ui::run`
//! installs the platform's, so a test can never open a browser.

use std::sync::Arc;

use futures::future::BoxFuture;

/// Reads the PDF at a wire path, at most 64 MiB of a regular file.
pub type Reader = Arc<dyn Fn(String) -> BoxFuture<'static, Result<Vec<u8>, String>> + Send + Sync>;

/// Opens an `http`, `https` or `mailto` URL from a PDF.
pub type LinkOpener = Arc<dyn Fn(String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

pub fn platform_reader() -> Reader {
    Arc::new(|path| {
        Box::pin(async move {
            crate::model::platform::spawn(explorer_platform::files::pdf_preview::read_pdf_bytes(
                path,
            ))
            .await
            .map_err(|e| e.to_string())
        })
    })
}

pub fn platform_links() -> LinkOpener {
    Arc::new(|url| {
        Box::pin(async move {
            crate::model::platform::spawn(explorer_platform::files::pdf_preview::open_pdf_link(url))
                .await
                .map_err(|e| e.to_string())
        })
    })
}

/// No browser in this build (tests, until `ui::run` installs the
/// platform's).
pub fn refusing_links() -> LinkOpener {
    Arc::new(|_| Box::pin(async { Err("No browser in this build".to_string()) }))
}
