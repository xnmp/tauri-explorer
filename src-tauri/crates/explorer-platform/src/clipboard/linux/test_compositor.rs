//! An in-process Wayland compositor for the data-control Cut owner (#927).
//!
//! The compositor speaks the real wire protocol through `wayland-server` and
//! implements just enough of a seat and of both data-control protocols: it
//! records the selection, announces every selection to every data device as
//! a compositor does, asks the selected source for its data through a pipe,
//! and cancels it as another client's selection would.
//!
//! A test fixture, compiled for this crate's tests and, through the
//! `test-support` feature, for other crates' tests (#2046): the owner tests in
//! `test_support/wayland_data_control_compositor.rs` drive it in-process, and
//! [`serve_on_socket`] serves it to real clients.

use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::Duration;
use wayland_protocols::ext::data_control::v1::server as ext;
use wayland_protocols_wlr::data_control::v1::server as wlr;
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::wl_seat;
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};

#[derive(Clone)]
pub(crate) enum Source {
    Ext(ext::ext_data_control_source_v1::ExtDataControlSourceV1),
    Wlr(wlr::zwlr_data_control_source_v1::ZwlrDataControlSourceV1),
}

#[derive(Clone)]
enum Device {
    Ext(ext::ext_data_control_device_v1::ExtDataControlDeviceV1),
    Wlr(wlr::zwlr_data_control_device_v1::ZwlrDataControlDeviceV1),
}

#[derive(Default)]
pub(crate) struct Compositor {
    /// Each source's offered types, by source.
    offered: Vec<(Source, Vec<String>)>,
    devices: Vec<Device>,
    pub(crate) selection: Option<Source>,
    /// Which protocol set the selection.
    pub(crate) protocol: Option<&'static str>,
}

impl Compositor {
    pub(crate) fn mime_types(&self, source: &Source) -> Vec<String> {
        self.offered
            .iter()
            .find(|(offered, _)| same(offered, source))
            .map(|(_, types)| types.clone())
            .unwrap_or_default()
    }

    /// Announce the selection to every data device, as a compositor does.
    fn announce(&self, handle: &DisplayHandle) {
        for device in &self.devices {
            self.announce_to(device, handle);
        }
    }

    /// Announce the selection to `device`. Its offer forwards each paste
    /// request to the selected source.
    fn announce_to(&self, device: &Device, handle: &DisplayHandle) {
        let Some(source) = self.selection.clone() else {
            match device {
                Device::Ext(device) => device.selection(None),
                Device::Wlr(device) => device.selection(None),
            }
            return;
        };
        let types = self.mime_types(&source);
        match device {
            Device::Ext(device) => {
                let Some(client) = device.client() else {
                    return;
                };
                let offer = client
                    .create_resource::<ext::ext_data_control_offer_v1::ExtDataControlOfferV1, _, Self>(
                        handle,
                        device.version(),
                        source,
                    )
                    .unwrap();
                device.data_offer(&offer);
                for mime in &types {
                    offer.offer(mime.clone());
                }
                device.selection(Some(&offer));
            }
            Device::Wlr(device) => {
                let Some(client) = device.client() else {
                    return;
                };
                let offer = client
                    .create_resource::<wlr::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, _, Self>(
                        handle,
                        device.version(),
                        source,
                    )
                    .unwrap();
                device.data_offer(&offer);
                for mime in &types {
                    offer.offer(mime.clone());
                }
                device.selection(Some(&offer));
            }
        }
    }

    /// Another client takes the selection: the compositor cancels ours.
    pub(crate) fn select(&mut self, source: Option<Source>, handle: &DisplayHandle) {
        if let Some(previous) = self.selection.take() {
            if !source.as_ref().is_some_and(|next| same(next, &previous)) {
                match previous {
                    Source::Ext(source) => source.cancelled(),
                    Source::Wlr(source) => source.cancelled(),
                }
            }
        }
        self.selection = source;
        self.announce(handle);
    }
}

/// Ask `source` for `mime_type`, written to `fd`.
pub(crate) fn request_data(source: &Source, mime_type: String, fd: std::os::fd::BorrowedFd<'_>) {
    match source {
        Source::Ext(source) => source.send(mime_type, fd),
        Source::Wlr(source) => source.send(mime_type, fd),
    }
}

fn same(a: &Source, b: &Source) -> bool {
    match (a, b) {
        (Source::Ext(a), Source::Ext(b)) => a.id() == b.id(),
        (Source::Wlr(a), Source::Wlr(b)) => a.id() == b.id(),
        _ => false,
    }
}

pub(crate) struct NoClientData;

impl ClientData for NoClientData {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

impl GlobalDispatch<wl_seat::WlSeat, ()> for Compositor {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_seat::WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_seat::WlSeat,
        _: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

macro_rules! data_control_server {
    (
        $name:literal,
        $variant:ident,
        $proto:ident,
        $manager_mod:ident :: $manager:ident,
        $device_mod:ident :: $device:ident,
        $source_mod:ident :: $source:ident,
        $offer_mod:ident :: $offer:ident
    ) => {
        impl GlobalDispatch<$proto::$manager_mod::$manager, ()> for Compositor {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$proto::$manager_mod::$manager>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(resource, ());
            }
        }

        impl Dispatch<$proto::$manager_mod::$manager, ()> for Compositor {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &$proto::$manager_mod::$manager,
                request: $proto::$manager_mod::Request,
                _: &(),
                handle: &DisplayHandle,
                init: &mut DataInit<'_, Self>,
            ) {
                match request {
                    $proto::$manager_mod::Request::CreateDataSource { id } => {
                        let source = init.init(id, ());
                        state.offered.push((Source::$variant(source), Vec::new()));
                    }
                    $proto::$manager_mod::Request::GetDataDevice { id, .. } => {
                        let device = Device::$variant(init.init(id, ()));
                        state.announce_to(&device, handle);
                        state.devices.push(device);
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<$proto::$source_mod::$source, ()> for Compositor {
            fn request(
                state: &mut Self,
                _: &Client,
                source: &$proto::$source_mod::$source,
                request: $proto::$source_mod::Request,
                _: &(),
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                if let $proto::$source_mod::Request::Offer { mime_type } = request {
                    let key = Source::$variant(source.clone());
                    if let Some((_, types)) = state
                        .offered
                        .iter_mut()
                        .find(|(offered, _)| same(offered, &key))
                    {
                        types.push(mime_type);
                    }
                }
            }
        }

        impl Dispatch<$proto::$device_mod::$device, ()> for Compositor {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &$proto::$device_mod::$device,
                request: $proto::$device_mod::Request,
                _: &(),
                handle: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                if let $proto::$device_mod::Request::SetSelection { source } = request {
                    state.protocol = Some($name);
                    state.select(source.map(Source::$variant), handle);
                }
            }
        }

        impl Dispatch<$proto::$offer_mod::$offer, Source> for Compositor {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &$proto::$offer_mod::$offer,
                request: $proto::$offer_mod::Request,
                source: &Source,
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                if let $proto::$offer_mod::Request::Receive { mime_type, fd } = request {
                    request_data(source, mime_type, fd.as_fd());
                }
            }
        }
    };
}

data_control_server!(
    "ext",
    Ext,
    ext,
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_device_v1::ExtDataControlDeviceV1,
    ext_data_control_source_v1::ExtDataControlSourceV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1
);

data_control_server!(
    "wlr",
    Wlr,
    wlr,
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
    zwlr_data_control_offer_v1::ZwlrDataControlOfferV1
);

pub(crate) fn display(ext_global: bool, wlr_global: bool) -> Display<Compositor> {
    let display = Display::<Compositor>::new().unwrap();
    let handle = display.handle();
    handle.create_global::<Compositor, wl_seat::WlSeat, ()>(7, ());
    if ext_global {
        handle.create_global::<Compositor, ext::ext_data_control_manager_v1::ExtDataControlManagerV1, ()>(1, ());
    }
    if wlr_global {
        handle.create_global::<Compositor, wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, ()>(2, ());
    }
    display
}

/// Serve this compositor, with both data-control protocols, on a socket at
/// `path` for the rest of the test process, so real clients (the app's owner
/// process, `wl-paste`, `wl-copy`) can use it. See the real-owner test in
/// `wayland.rs`. Other crates' tests reach it as
/// `clipboard::serve_wayland_test_compositor` (`test-support`).
pub fn serve_on_socket(path: std::path::PathBuf) {
    let socket = wayland_server::ListeningSocket::bind_absolute(path).unwrap();
    std::thread::spawn(move || {
        let mut display = display(true, true);
        let mut compositor = Compositor::default();
        loop {
            while let Some(stream) = socket.accept().unwrap() {
                display
                    .handle()
                    .insert_client(stream, Arc::new(NoClientData))
                    .unwrap();
            }
            display.dispatch_clients(&mut compositor).unwrap();
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    });
}
