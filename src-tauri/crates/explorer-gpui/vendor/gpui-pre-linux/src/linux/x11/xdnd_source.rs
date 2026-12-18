//! explorer-gpui patch (AUD-5b): an XDND *source* (protocol version 5), so a
//! file drag that leaves the window on X11 becomes an OS drag offering
//! `text/uri-list`, as it already does on Wayland.
//!
//! [`step`] is the protocol as a pure transition `(State, Event) ->
//! (State, Vec<Request>)`. [`XdndSource`] is the thin layer that turns
//! pointer motion, client messages and selection requests into [`Event`]s and
//! the [`Request`]s into X calls. It is generic over the connection so the
//! tests drive it against a private Xvfb.

use anyhow::{Context as _, bail};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::xproto::{
        Atom, AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt as _, EventMask,
        PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Window,
    },
    wrapper::ConnectionExt as _,
};

use super::XcbAtoms;

/// The newest XDND version spoken; a target's `XdndAware` version caps it.
const PROTOCOL_VERSION: u32 = 5;
/// `XdndFinished` exists from version 2 on.
const FIRST_VERSION_WITH_FINISHED: u32 = 2;

/// A window that advertised `XdndAware`, with the version both sides speak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub window: Window,
    pub version: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Copy,
    Move,
}

/// A target the pointer is over, and what it has said about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Over {
    target: Target,
    accepted: bool,
    /// A `XdndPosition` is out and its `XdndStatus` has not come back; the
    /// protocol asks for at most one in flight.
    awaiting_status: bool,
    /// The newest motion that arrived meanwhile.
    pending: Option<((i16, i16), Action)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Dragging(Option<Over>),
    /// `XdndDrop` is sent; waiting for `XdndFinished`.
    Dropping(Target),
    Ended,
}

impl State {
    pub(crate) fn new() -> Self {
        State::Dragging(None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The pointer moved to root coordinates `at`; `under` is the aware
    /// window there.
    Moved {
        at: (i16, i16),
        action: Action,
        under: Option<Target>,
    },
    Status {
        from: Window,
        accepted: bool,
    },
    Released,
    Finished {
        from: Window,
        accepted: bool,
    },
    /// The target never answered `XdndDrop`.
    TimedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Enter(Target),
    Position {
        target: Target,
        at: (i16, i16),
        action: Action,
    },
    Leave(Target),
    Drop(Target),
    /// Start the `TimedOut` timer.
    ArmTimeout,
    /// The drag is over; `delivered` is whether a target took the files.
    Done {
        delivered: bool,
    },
}

pub(crate) fn step(state: State, event: Event) -> (State, Vec<Request>) {
    use Request::*;
    match (state, event) {
        (State::Dragging(over), Event::Moved { at, action, under }) => match (over, under) {
            (Some(over), Some(under)) if over.target == under => {
                if over.awaiting_status {
                    let over = Over {
                        pending: Some((at, action)),
                        ..over
                    };
                    (State::Dragging(Some(over)), vec![])
                } else {
                    let over = Over {
                        awaiting_status: true,
                        ..over
                    };
                    let target = over.target;
                    (
                        State::Dragging(Some(over)),
                        vec![Position { target, at, action }],
                    )
                }
            }
            (previous, Some(target)) => {
                let mut requests: Vec<Request> = previous
                    .map(|over| Leave(over.target))
                    .into_iter()
                    .collect();
                requests.push(Enter(target));
                requests.push(Position { target, at, action });
                let over = Over {
                    target,
                    accepted: false,
                    awaiting_status: true,
                    pending: None,
                };
                (State::Dragging(Some(over)), requests)
            }
            (previous, None) => (
                State::Dragging(None),
                previous
                    .map(|over| Leave(over.target))
                    .into_iter()
                    .collect(),
            ),
        },
        (State::Dragging(Some(over)), Event::Status { from, accepted })
            if from == over.target.window =>
        {
            let mut over = Over {
                accepted,
                awaiting_status: false,
                ..over
            };
            let mut requests = vec![];
            if let Some((at, action)) = over.pending.take() {
                over.awaiting_status = true;
                requests.push(Position {
                    target: over.target,
                    at,
                    action,
                });
            }
            (State::Dragging(Some(over)), requests)
        }
        (State::Dragging(Some(over)), Event::Released) if over.accepted => {
            let target = over.target;
            if target.version >= FIRST_VERSION_WITH_FINISHED {
                (State::Dropping(target), vec![Drop(target), ArmTimeout])
            } else {
                (State::Ended, vec![Drop(target), Done { delivered: true }])
            }
        }
        (State::Dragging(over), Event::Released) => (
            State::Ended,
            over.map(|over| Leave(over.target))
                .into_iter()
                .chain([Done { delivered: false }])
                .collect(),
        ),
        (State::Dropping(target), Event::Finished { from, accepted }) if from == target.window => (
            State::Ended,
            vec![Done {
                delivered: accepted,
            }],
        ),
        (State::Dropping(_), Event::TimedOut) => (State::Ended, vec![Done { delivered: false }]),
        (state, _) => (state, vec![]),
    }
}

/// What the owner of an [`XdndSource`] must do after an event.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Call [`XdndSource::timed_out`] after [`DROP_TIMEOUT`] unless the drag
    /// ends first.
    pub arm_timeout: bool,
    /// `Some(delivered)` once the drag is over.
    pub done: Option<bool>,
}

pub(crate) const DROP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

pub(crate) struct XdndSource {
    state: State,
    pub(crate) window: Window,
    root: Window,
    uri_list: Vec<u8>,
}

impl XdndSource {
    /// Takes `XdndSelection` for `window` (a drag source's first act).
    pub(crate) fn start<C: Connection>(
        conn: &C,
        atoms: &XcbAtoms,
        window: Window,
        root: Window,
        uri_list: String,
    ) -> anyhow::Result<Self> {
        conn.set_selection_owner(window, atoms.XdndSelection, CURRENT_TIME)?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            atoms.XdndActionList,
            AtomEnum::ATOM,
            &[atoms.XdndActionCopy, atoms.XdndActionMove],
        )?;
        let owner = conn
            .get_selection_owner(atoms.XdndSelection)?
            .reply()?
            .owner;
        if owner != window {
            bail!("XdndSelection is owned by window {owner:#x}, not the drag source");
        }
        Ok(Self {
            state: State::new(),
            window,
            root,
            uri_list: uri_list.into_bytes(),
        })
    }

    pub(crate) fn pointer_moved<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
        at: (i16, i16),
        copy: bool,
    ) -> anyhow::Result<Outcome> {
        let under = find_target(conn, atoms, self.root, at)?;
        let action = if copy { Action::Copy } else { Action::Move };
        self.feed(conn, atoms, Event::Moved { at, action, under })
    }

    pub(crate) fn released<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
    ) -> anyhow::Result<Outcome> {
        self.feed(conn, atoms, Event::Released)
    }

    pub(crate) fn timed_out<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
    ) -> anyhow::Result<Outcome> {
        self.feed(conn, atoms, Event::TimedOut)
    }

    /// `None` when `message` is not one the source reads.
    pub(crate) fn client_message<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
        message: &ClientMessageEvent,
    ) -> Option<anyhow::Result<Outcome>> {
        let [from, flags, ..] = message.data.as_data32();
        let event = if message.type_ == atoms.XdndStatus {
            Event::Status {
                from,
                accepted: flags & 1 == 1,
            }
        } else if message.type_ == atoms.XdndFinished {
            // Only version 5 reports whether the target took the drop.
            Event::Finished {
                from,
                accepted: flags & 1 == 1
                    || matches!(self.state, State::Dropping(t) if t.version < PROTOCOL_VERSION),
            }
        } else {
            return None;
        };
        Some(self.feed(conn, atoms, event))
    }

    /// Answers a request for `XdndSelection`: `TARGETS`, or `text/uri-list`.
    pub(crate) fn serve_selection_request<C: Connection>(
        &self,
        conn: &C,
        atoms: &XcbAtoms,
        request: &SelectionRequestEvent,
    ) -> anyhow::Result<()> {
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        // A list too big for one request would need INCR; refuse it.
        let fits = self.uri_list.len() + 64 <= conn.maximum_request_bytes();
        let served = if request.selection != atoms.XdndSelection {
            false
        } else if request.target == atoms.TARGETS {
            conn.change_property32(
                PropMode::REPLACE,
                request.requestor,
                property,
                AtomEnum::ATOM,
                &[atoms.TARGETS, atoms.TextUriList],
            )?;
            true
        } else if request.target == atoms.TextUriList && fits {
            conn.change_property8(
                PropMode::REPLACE,
                request.requestor,
                property,
                atoms.TextUriList,
                &self.uri_list,
            )?;
            true
        } else {
            false
        };
        let notify = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if served { property } else { NONE },
        };
        conn.send_event(false, request.requestor, EventMask::NO_EVENT, notify)?;
        conn.flush()?;
        Ok(())
    }

    fn feed<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
        event: Event,
    ) -> anyhow::Result<Outcome> {
        let (state, requests) = step(self.state, event);
        self.state = state;
        let mut outcome = Outcome::default();
        for request in requests {
            match request {
                Request::ArmTimeout => outcome.arm_timeout = true,
                Request::Done { delivered } => {
                    outcome.done = Some(delivered);
                    self.release_selection(conn, atoms)?;
                }
                request => self.send(conn, atoms, request)?,
            }
        }
        conn.flush()?;
        Ok(outcome)
    }

    fn release_selection<C: Connection>(&self, conn: &C, atoms: &XcbAtoms) -> anyhow::Result<()> {
        let owner = conn
            .get_selection_owner(atoms.XdndSelection)?
            .reply()?
            .owner;
        if owner == self.window {
            conn.set_selection_owner(NONE, atoms.XdndSelection, CURRENT_TIME)?;
        }
        Ok(())
    }

    fn send<C: Connection>(
        &self,
        conn: &C,
        atoms: &XcbAtoms,
        request: Request,
    ) -> anyhow::Result<()> {
        let source = self.window;
        let (target, type_, data) = match request {
            Request::Enter(target) => (
                target,
                atoms.XdndEnter,
                // Flags: no XdndTypeList (bit 0), one type offered.
                [source, target.version << 24, atoms.TextUriList, NONE, NONE],
            ),
            Request::Position { target, at, action } => {
                let (x, y) = (at.0 as u16 as u32, at.1 as u16 as u32);
                let action = match action {
                    Action::Copy => atoms.XdndActionCopy,
                    Action::Move => atoms.XdndActionMove,
                };
                (
                    target,
                    atoms.XdndPosition,
                    [source, 0, x << 16 | y, CURRENT_TIME, action],
                )
            }
            Request::Leave(target) => (target, atoms.XdndLeave, [source, 0, 0, 0, 0]),
            Request::Drop(target) => (target, atoms.XdndDrop, [source, 0, CURRENT_TIME, 0, 0]),
            Request::ArmTimeout | Request::Done { .. } => return Ok(()),
        };
        send_message(conn, target.window, type_, data)
    }
}

fn send_message<C: Connection>(
    conn: &C,
    window: Window,
    type_: Atom,
    data: [u32; 5],
) -> anyhow::Result<()> {
    let message = ClientMessageEvent {
        response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
        format: 32,
        sequence: 0,
        window,
        type_,
        data: ClientMessageData::from(data),
    };
    conn.send_event(false, window, EventMask::NO_EVENT, message)
        .context("sending an XDND message")?;
    Ok(())
}

/// The first `XdndAware` window under root coordinates `at`, found by walking
/// the window tree down from `root` (a reparenting window manager's frame is
/// not aware; the client window inside it is).
fn find_target<C: Connection>(
    conn: &C,
    atoms: &XcbAtoms,
    root: Window,
    at: (i16, i16),
) -> anyhow::Result<Option<Target>> {
    let mut window = root;
    loop {
        let child = conn
            .translate_coordinates(root, window, at.0, at.1)?
            .reply()?
            .child;
        if child == NONE {
            return Ok(None);
        }
        let aware = conn
            .get_property(false, child, atoms.XdndAware, AtomEnum::ATOM, 0, 1)?
            .reply()?;
        if let Some(version) = aware.value32().and_then(|mut values| values.next()) {
            return Ok(Some(Target {
                window: child,
                version: version.min(PROTOCOL_VERSION),
            }));
        }
        window = child;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: Target = Target {
        window: 7,
        version: 5,
    };
    const OTHER: Target = Target {
        window: 9,
        version: 5,
    };

    fn moved(at: (i16, i16), under: Option<Target>) -> Event {
        Event::Moved {
            at,
            action: Action::Move,
            under,
        }
    }

    fn run(events: &[Event]) -> (State, Vec<Request>) {
        events
            .iter()
            .fold((State::new(), vec![]), |(state, mut all), event| {
                let (state, requests) = step(state, *event);
                all.extend(requests);
                (state, all)
            })
    }

    fn position(target: Target, at: (i16, i16)) -> Request {
        Request::Position {
            target,
            at,
            action: Action::Move,
        }
    }

    #[test]
    fn entering_a_target_sends_enter_then_position() {
        let (_, requests) = run(&[moved((1, 2), Some(TARGET))]);
        assert_eq!(
            requests,
            vec![Request::Enter(TARGET), position(TARGET, (1, 2))]
        );
    }

    #[test]
    fn motion_over_empty_space_sends_nothing() {
        let (_, requests) = run(&[moved((1, 2), None), moved((3, 4), None)]);
        assert_eq!(requests, vec![]);
    }

    #[test]
    fn only_one_position_is_in_flight_and_the_newest_motion_follows_the_status() {
        let (state, requests) = run(&[
            moved((1, 1), Some(TARGET)),
            moved((2, 2), Some(TARGET)),
            moved((3, 3), Some(TARGET)),
        ]);
        assert_eq!(
            requests,
            vec![Request::Enter(TARGET), position(TARGET, (1, 1))]
        );
        let (_, requests) = step(
            state,
            Event::Status {
                from: TARGET.window,
                accepted: true,
            },
        );
        assert_eq!(requests, vec![position(TARGET, (3, 3))]);
    }

    #[test]
    fn moving_to_another_window_leaves_the_first() {
        let (_, requests) = run(&[moved((1, 1), Some(TARGET)), moved((2, 2), Some(OTHER))]);
        assert_eq!(
            requests,
            vec![
                Request::Enter(TARGET),
                position(TARGET, (1, 1)),
                Request::Leave(TARGET),
                Request::Enter(OTHER),
                position(OTHER, (2, 2)),
            ]
        );
    }

    #[test]
    fn leaving_every_target_sends_leave() {
        let (_, requests) = run(&[moved((1, 1), Some(TARGET)), moved((2, 2), None)]);
        assert_eq!(requests.last(), Some(&Request::Leave(TARGET)));
    }

    fn accepted(target: Target) -> Event {
        Event::Status {
            from: target.window,
            accepted: true,
        }
    }

    #[test]
    fn releasing_over_an_accepting_target_drops_and_waits_for_finished() {
        let (state, requests) = run(&[
            moved((1, 1), Some(TARGET)),
            accepted(TARGET),
            Event::Released,
        ]);
        assert_eq!(
            requests[requests.len() - 2..],
            [Request::Drop(TARGET), Request::ArmTimeout]
        );
        assert_eq!(state, State::Dropping(TARGET));
        let (state, requests) = step(
            state,
            Event::Finished {
                from: TARGET.window,
                accepted: true,
            },
        );
        assert_eq!(state, State::Ended);
        assert_eq!(requests, vec![Request::Done { delivered: true }]);
    }

    #[test]
    fn releasing_over_a_refusing_target_leaves_without_dropping() {
        let (state, requests) = run(&[
            moved((1, 1), Some(TARGET)),
            Event::Status {
                from: TARGET.window,
                accepted: false,
            },
            Event::Released,
        ]);
        assert_eq!(state, State::Ended);
        assert!(!requests.contains(&Request::Drop(TARGET)));
        assert_eq!(
            requests[requests.len() - 2..],
            [Request::Leave(TARGET), Request::Done { delivered: false }]
        );
    }

    #[test]
    fn releasing_before_the_first_status_does_not_drop() {
        let (_, requests) = run(&[moved((1, 1), Some(TARGET)), Event::Released]);
        assert!(!requests.contains(&Request::Drop(TARGET)));
    }

    #[test]
    fn releasing_over_nothing_just_ends() {
        let (state, requests) = run(&[moved((1, 1), None), Event::Released]);
        assert_eq!(state, State::Ended);
        assert_eq!(requests, vec![Request::Done { delivered: false }]);
    }

    #[test]
    fn a_finished_refusal_reports_not_delivered() {
        let (state, _) = run(&[
            moved((1, 1), Some(TARGET)),
            accepted(TARGET),
            Event::Released,
        ]);
        let (_, requests) = step(
            state,
            Event::Finished {
                from: TARGET.window,
                accepted: false,
            },
        );
        assert_eq!(requests, vec![Request::Done { delivered: false }]);
    }

    #[test]
    fn a_target_that_never_finishes_times_out() {
        let (state, _) = run(&[
            moved((1, 1), Some(TARGET)),
            accepted(TARGET),
            Event::Released,
        ]);
        let (state, requests) = step(state, Event::TimedOut);
        assert_eq!(state, State::Ended);
        assert_eq!(requests, vec![Request::Done { delivered: false }]);
    }

    #[test]
    fn a_target_without_finished_support_ends_at_the_drop() {
        let old = Target {
            window: 3,
            version: 1,
        };
        let (state, requests) = run(&[moved((1, 1), Some(old)), accepted(old), Event::Released]);
        assert_eq!(state, State::Ended);
        assert_eq!(
            requests[requests.len() - 2..],
            [Request::Drop(old), Request::Done { delivered: true }]
        );
    }

    #[test]
    fn messages_from_other_windows_are_ignored() {
        let (state, _) = run(&[moved((1, 1), Some(TARGET)), accepted(OTHER)]);
        let (_, requests) = step(state, Event::Released);
        assert!(!requests.contains(&Request::Drop(TARGET)));
    }

    #[test]
    fn nothing_happens_after_the_drag_ended() {
        let (state, _) = run(&[Event::Released]);
        let (state, requests) = step(state, moved((1, 1), Some(TARGET)));
        assert_eq!((state, requests), (State::Ended, vec![]));
    }

    /// The protocol against a real X server: a private Xvfb, a second
    /// client acting as the drop target.
    mod xvfb {
        use super::super::*;
        use std::{
            io::{BufRead as _, BufReader},
            process::{Child, Command, Stdio},
            sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
                mpsc::{Receiver, Sender, channel},
            },
            thread::JoinHandle,
            time::{Duration, Instant},
        };
        use x11rb::{
            protocol::{
                Event as XEvent,
                xproto::{CreateWindowAux, WindowClass},
            },
            rust_connection::RustConnection,
        };

        /// Xvfb on a display number it picks itself; killed by PID on drop.
        struct Server {
            child: Child,
            display: String,
        }

        impl Server {
            fn start() -> Self {
                let mut child = Command::new("Xvfb")
                    .args([
                        "-displayfd",
                        "1",
                        "-screen",
                        "0",
                        "640x480x24",
                        "-nolisten",
                        "tcp",
                    ])
                    .env_remove("DISPLAY")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("Xvfb must be installed to run the XDND tests");
                let mut number = String::new();
                BufReader::new(child.stdout.take().unwrap())
                    .read_line(&mut number)
                    .unwrap();
                Self {
                    child,
                    display: format!(":{}", number.trim()),
                }
            }

            fn connect(&self) -> (RustConnection, XcbAtoms) {
                let (conn, _) = RustConnection::connect(Some(&self.display)).unwrap();
                let atoms = XcbAtoms::new(&conn).unwrap().reply().unwrap();
                (conn, atoms)
            }
        }

        impl Drop for Server {
            fn drop(&mut self) {
                self.child.kill().ok();
                self.child.wait().ok();
            }
        }

        #[derive(Clone, Copy, PartialEq)]
        enum Behaviour {
            Accept,
            Refuse,
            /// Takes the data but never sends `XdndFinished`.
            NeverFinish,
        }

        struct DropTarget {
            log: Receiver<String>,
            stop: Arc<AtomicBool>,
            thread: Option<JoinHandle<()>>,
        }

        impl Drop for DropTarget {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::SeqCst);
                if let Some(thread) = self.thread.take() {
                    thread.join().ok();
                }
            }
        }

        /// A 200x200 `XdndAware` (v5) window at the root's origin that logs
        /// what it receives.
        fn spawn_target(server: &Server, behaviour: Behaviour) -> DropTarget {
            let (conn, atoms) = server.connect();
            let root = conn.setup().roots[0].root;
            let window = conn.generate_id().unwrap();
            conn.create_window(
                0,
                window,
                root,
                0,
                0,
                200,
                200,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
            conn.change_property32(
                PropMode::REPLACE,
                window,
                atoms.XdndAware,
                AtomEnum::ATOM,
                &[5],
            )
            .unwrap();
            conn.map_window(window).unwrap();
            conn.get_input_focus().unwrap().reply().unwrap();

            let (sender, log) = channel::<String>();
            let stop = Arc::new(AtomicBool::new(false));
            let thread = std::thread::spawn({
                let stop = stop.clone();
                move || target_loop(conn, atoms, window, behaviour, sender, stop)
            });
            DropTarget {
                log,
                stop,
                thread: Some(thread),
            }
        }

        fn target_loop(
            conn: RustConnection,
            atoms: XcbAtoms,
            window: Window,
            behaviour: Behaviour,
            log: Sender<String>,
            stop: Arc<AtomicBool>,
        ) {
            let mut source = NONE;
            while !stop.load(Ordering::SeqCst) {
                let Some(event) = conn.poll_for_event().unwrap() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                match event {
                    XEvent::ClientMessage(message) => {
                        let data = message.data.as_data32();
                        if message.type_ == atoms.XdndEnter {
                            let offered = if data[2] == atoms.TextUriList {
                                "text/uri-list"
                            } else {
                                "other"
                            };
                            log.send(format!("enter v{} {offered}", data[1] >> 24)).ok();
                        } else if message.type_ == atoms.XdndPosition {
                            source = data[0];
                            let action = if data[4] == atoms.XdndActionMove {
                                "move"
                            } else if data[4] == atoms.XdndActionCopy {
                                "copy"
                            } else {
                                "other"
                            };
                            log.send(format!(
                                "position {},{} {action}",
                                data[2] >> 16,
                                data[2] & 0xffff
                            ))
                            .ok();
                            let accept = behaviour != Behaviour::Refuse;
                            let reply = [
                                window,
                                accept as u32,
                                0,
                                0,
                                if accept { data[4] } else { NONE },
                            ];
                            send_message(&conn, source, atoms.XdndStatus, reply).unwrap();
                            conn.flush().unwrap();
                        } else if message.type_ == atoms.XdndLeave {
                            log.send("leave".into()).ok();
                        } else if message.type_ == atoms.XdndDrop {
                            log.send("drop".into()).ok();
                            conn.convert_selection(
                                window,
                                atoms.XdndSelection,
                                atoms.TextUriList,
                                atoms.XDND_DATA,
                                data[2],
                            )
                            .unwrap();
                            conn.flush().unwrap();
                        }
                    }
                    XEvent::SelectionNotify(_) => {
                        let reply = conn
                            .get_property(true, window, atoms.XDND_DATA, AtomEnum::ANY, 0, 1024)
                            .unwrap()
                            .reply()
                            .unwrap();
                        let text = String::from_utf8(reply.value).unwrap();
                        log.send(format!("data {text:?}")).ok();
                        if behaviour == Behaviour::Accept {
                            send_message(
                                &conn,
                                source,
                                atoms.XdndFinished,
                                [window, 1, atoms.XdndActionMove, 0, 0],
                            )
                            .unwrap();
                            conn.flush().unwrap();
                        }
                    }
                    _ => {}
                }
            }
        }

        struct Source {
            conn: RustConnection,
            atoms: XcbAtoms,
            drag: XdndSource,
        }

        const URIS: &str = "file:///tmp/a%20b.txt\r\nfile:///tmp/c.txt\r\n";

        fn start_source(server: &Server) -> Source {
            let (conn, atoms) = server.connect();
            let root = conn.setup().roots[0].root;
            let window = conn.generate_id().unwrap();
            conn.create_window(
                0,
                window,
                root,
                300,
                300,
                10,
                10,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
            let drag = XdndSource::start(&conn, &atoms, window, root, URIS.into()).unwrap();
            Source { conn, atoms, drag }
        }

        impl Source {
            /// Handles incoming events as the client's loop would, until
            /// `done(outcome so far)` or the time is up. Returns the last
            /// `done` the drag reported.
            fn pump(&mut self, wait: Duration, mut finished: impl FnMut() -> bool) -> Option<bool> {
                let deadline = Instant::now() + wait;
                let mut done = None;
                while Instant::now() < deadline && !(finished() && done.is_some()) {
                    match self.conn.poll_for_event().unwrap() {
                        Some(XEvent::ClientMessage(message)) => {
                            if let Some(outcome) =
                                self.drag.client_message(&self.conn, &self.atoms, &message)
                            {
                                done = outcome.unwrap().done.or(done);
                            }
                        }
                        Some(XEvent::SelectionRequest(request)) => self
                            .drag
                            .serve_selection_request(&self.conn, &self.atoms, &request)
                            .unwrap(),
                        Some(_) => {}
                        None => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
                done
            }
        }

        /// Reads the target's log until `entry` shows or a few seconds pass.
        fn wait_for(target: &DropTarget, seen: &mut Vec<String>, entry: &str) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !seen.iter().any(|line| line.starts_with(entry)) && Instant::now() < deadline {
                if let Ok(line) = target.log.recv_timeout(Duration::from_millis(20)) {
                    seen.push(line);
                }
            }
        }

        fn drain(target: &DropTarget, seen: &mut Vec<String>) {
            while let Ok(line) = target.log.try_recv() {
                seen.push(line);
            }
        }

        /// Drags to (50, 50), lets the target answer, and returns the log.
        fn hover(source: &mut Source, target: &DropTarget) -> Vec<String> {
            let mut seen = vec![];
            let outcome = source
                .drag
                .pointer_moved(&source.conn, &source.atoms, (50, 50), false)
                .unwrap();
            assert_eq!(outcome.done, None);
            wait_for(target, &mut seen, "position");
            // Let the XdndStatus reach the source before the release.
            source.pump(Duration::from_millis(150), || false);
            seen
        }

        #[test]
        fn a_drop_hands_the_target_the_uris_and_the_source_sees_it_finish() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept);
            let mut source = start_source(&server);
            let mut seen = hover(&mut source, &target);

            let released = source.drag.released(&source.conn, &source.atoms).unwrap();
            assert!(released.arm_timeout);
            assert_eq!(released.done, None, "the drop is not over until Finished");
            let done = source.pump(Duration::from_secs(5), || true);
            wait_for(&target, &mut seen, "data");
            drain(&target, &mut seen);

            assert_eq!(done, Some(true));
            assert_eq!(
                seen,
                [
                    "enter v5 text/uri-list".to_string(),
                    "position 50,50 move".into(),
                    "drop".into(),
                    format!("data {URIS:?}"),
                ]
            );
            let owner = source
                .conn
                .get_selection_owner(source.atoms.XdndSelection)
                .unwrap()
                .reply()
                .unwrap()
                .owner;
            assert_eq!(owner, NONE, "the selection is released when the drag ends");
        }

        #[test]
        fn holding_ctrl_offers_copy() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept);
            let mut source = start_source(&server);
            source
                .drag
                .pointer_moved(&source.conn, &source.atoms, (20, 30), true)
                .unwrap();
            let mut seen = vec![];
            wait_for(&target, &mut seen, "position");
            assert_eq!(seen.last().map(String::as_str), Some("position 20,30 copy"));
        }

        #[test]
        fn a_target_that_refuses_gets_a_leave_and_no_drop() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Refuse);
            let mut source = start_source(&server);
            let mut seen = hover(&mut source, &target);

            let released = source.drag.released(&source.conn, &source.atoms).unwrap();
            assert_eq!(released.done, Some(false));
            wait_for(&target, &mut seen, "leave");
            assert_eq!(seen.last().map(String::as_str), Some("leave"));
            assert!(!seen.iter().any(|line| line == "drop"));
        }

        #[test]
        fn a_target_that_never_finishes_ends_the_drag_on_timeout() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::NeverFinish);
            let mut source = start_source(&server);
            let mut seen = hover(&mut source, &target);

            source.drag.released(&source.conn, &source.atoms).unwrap();
            assert_eq!(source.pump(Duration::from_millis(400), || true), None);
            wait_for(&target, &mut seen, "data");
            assert!(seen.iter().any(|line| line.starts_with("data")));

            let outcome = source.drag.timed_out(&source.conn, &source.atoms).unwrap();
            assert_eq!(outcome.done, Some(false));
        }

        #[test]
        fn releasing_over_no_target_sends_nothing() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept);
            let mut source = start_source(&server);
            let moved = source
                .drag
                .pointer_moved(&source.conn, &source.atoms, (500, 400), false)
                .unwrap();
            assert_eq!(moved, Outcome::default());
            let released = source.drag.released(&source.conn, &source.atoms).unwrap();
            assert_eq!(released.done, Some(false));
            std::thread::sleep(Duration::from_millis(100));
            let mut seen = vec![];
            drain(&target, &mut seen);
            assert_eq!(seen, Vec::<String>::new());
        }
    }
}
