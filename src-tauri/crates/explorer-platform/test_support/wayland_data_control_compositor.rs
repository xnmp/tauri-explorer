//! The data-control owner against the in-process Wayland compositor
//! (`clipboard/linux/test_compositor.rs`, #927).

use super::{serve, Served};
use crate::clipboard::linux::test_compositor::{display, request_data, Compositor, NoClientData};
use crate::clipboard::linux::wayland::{FILE_LIST_TYPE, OWNER_TYPE};
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_client::Connection;
use wayland_server::Display;

struct Session {
    display: Display<Compositor>,
    compositor: Compositor,
    owner: std::thread::JoinHandle<Result<Served, String>>,
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const PAYLOAD: &[u8] = b"copy\nfile:///tmp/a%20b.txt";

/// Start a compositor with the given globals and connect an owner to it.
fn start(ext_global: bool, wlr_global: bool) -> Session {
    let display = display(ext_global, wlr_global);
    let (server_end, client_end) = UnixStream::pair().unwrap();
    display
        .handle()
        .insert_client(server_end, Arc::new(NoClientData))
        .unwrap();
    let owner = std::thread::spawn(move || {
        let connection = Connection::from_socket(client_end).map_err(|e| e.to_string())?;
        serve(
            &connection,
            vec![
                (FILE_LIST_TYPE.to_owned(), PAYLOAD.to_vec()),
                (OWNER_TYPE.to_owned(), TOKEN.as_bytes().to_vec()),
            ],
        )
    });
    Session {
        display,
        compositor: Compositor::default(),
        owner,
    }
}

impl Session {
    /// Run the compositor until `done` holds or the owner thread ends.
    fn pump_until(&mut self, done: impl Fn(&Compositor) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(&self.compositor) && !self.owner.is_finished() {
            assert!(Instant::now() < deadline, "the compositor never saw it");
            self.display.dispatch_clients(&mut self.compositor).unwrap();
            self.display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Paste `mime_type` from the selection, as another client would.
    fn paste(&mut self, mime_type: &str) -> Vec<u8> {
        let (mut reader, writer) = std::io::pipe().unwrap();
        let source = self.compositor.selection.as_ref().expect("a selection");
        request_data(source, mime_type.to_owned(), writer.as_fd());
        self.display.flush_clients().unwrap();
        drop(writer);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        bytes
    }

    /// Another client takes the selection: the compositor cancels ours.
    fn replace_selection(mut self) -> Result<Served, String> {
        assert!(self.compositor.selection.is_some());
        self.compositor.select(None, &self.display.handle());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.owner.is_finished() {
            assert!(Instant::now() < deadline, "the owner never exited");
            self.display.dispatch_clients(&mut self.compositor).unwrap();
            self.display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        self.owner.join().unwrap()
    }
}

fn assert_serves_until_replaced(ext_global: bool, wlr_global: bool, protocol: &str) {
    let mut session = start(ext_global, wlr_global);
    session.pump_until(|compositor| compositor.selection.is_some());
    assert_eq!(session.compositor.protocol, Some(protocol));
    let selection = session.compositor.selection.clone().unwrap();
    assert_eq!(
        session.compositor.mime_types(&selection),
        vec![FILE_LIST_TYPE.to_owned(), OWNER_TYPE.to_owned()],
        "the file list first, so it stays the preferred type"
    );
    assert_eq!(
        session.paste(FILE_LIST_TYPE),
        PAYLOAD,
        "unchanged file list"
    );
    assert_eq!(
        session.paste(OWNER_TYPE),
        TOKEN.as_bytes(),
        "this write's token"
    );
    assert_eq!(session.paste("text/plain"), b"", "nothing else is offered");
    assert!(
        !session.owner.is_finished(),
        "the owner serves until replaced"
    );
    assert_eq!(session.replace_selection(), Ok(Served::Replaced));
}

#[test]
fn the_owner_offers_its_token_beside_the_file_list_until_replaced() {
    assert_serves_until_replaced(true, false, "ext");
    assert_serves_until_replaced(false, true, "wlr");
    // The standard protocol wins where a compositor offers both.
    assert_serves_until_replaced(true, true, "ext");
}

#[test]
fn without_data_control_the_owner_reports_it_and_sets_nothing() {
    let mut session = start(false, false);
    session.pump_until(|_| false);
    assert_eq!(session.owner.join().unwrap(), Ok(Served::NoDataControl));
    assert!(session.compositor.selection.is_none());
}

#[test]
fn the_request_framing_round_trips_and_rejects_malformed_input() {
    let request = super::encode_request(TOKEN, PAYLOAD);
    assert_eq!(
        super::decode_request(&request),
        Some((TOKEN.as_bytes(), PAYLOAD))
    );
    assert_eq!(super::decode_request(b"no newline"), None);
    assert_eq!(super::decode_request(b"\ncopy\nfile:///a"), None);
    assert_eq!(super::decode_request(b"token\n"), None);
}

#[test]
fn data_control_is_found_under_either_name() {
    for (ext, wlr) in [(true, false), (false, true), (false, false)] {
        let mut display = display(ext, wlr);
        let mut compositor = Compositor::default();
        let (client, server) = UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(NoClientData))
            .unwrap();
        let probe = std::thread::spawn(move || {
            super::offered_on(&Connection::from_socket(client).unwrap())
        });
        while !probe.is_finished() {
            display.dispatch_clients(&mut compositor).unwrap();
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(probe.join().unwrap(), ext || wlr, "ext {ext}, wlr {wlr}");
    }
}
