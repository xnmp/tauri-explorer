//! explorer-gpui patch (AUD-5b): an XDND *source* (protocol version 5), so a
//! file drag that leaves the window on X11 becomes an OS drag offering
//! `text/uri-list`, as it already does on Wayland.
//!
//! Only `XdndActionCopy` is offered, as the WebView app's native drag does for
//! external targets (`docs/lessons/29-drop-policy-differential.md`: Copy-only
//! native handoffs; intent never comes from the source's action offer).
//!
//! [`step`] is the protocol as a pure transition `(State, Event) ->
//! (State, Vec<Request>)`. [`XdndSource`] is the thin layer that turns
//! pointer motion, client messages and selection requests into [`Event`]s and
//! the [`Request`]s into X calls. It is generic over the connection so the
//! tests drive it against a private Xvfb.

use anyhow::bail;
use calloop::{
    LoopHandle, RegistrationToken,
    timer::{TimeoutAction, Timer},
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::xproto::{
        Atom, AtomEnum, CLIENT_MESSAGE_EVENT, ClientMessageData, ClientMessageEvent,
        ConnectionExt as _, EventMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
        SelectionRequestEvent, Window,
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
    /// The window the pointer is over; messages name it.
    pub window: Window,
    /// Where messages are sent: the window's `XdndProxy`, else the window.
    pub dest: Window,
    pub version: u32,
}

impl Target {
    /// Replies name the target window, or its proxy.
    fn answers_for(&self, from: Window) -> bool {
        from == self.window || from == self.dest
    }
}

/// The root-coordinate rectangle a target's `XdndStatus` says needs no more
/// `XdndPosition` while the pointer stays inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    /// `None` for the empty rectangle, which means "always send".
    fn from_status(packed_origin: u32, packed_size: u32) -> Option<Self> {
        let rect = Self {
            x: (packed_origin >> 16) as i16,
            y: packed_origin as i16,
            width: (packed_size >> 16) as u16,
            height: packed_size as u16,
        };
        (rect.width > 0 && rect.height > 0).then_some(rect)
    }

    fn contains(&self, (x, y): (i16, i16)) -> bool {
        let (x, y) = (i32::from(x), i32::from(y));
        x >= i32::from(self.x)
            && y >= i32::from(self.y)
            && x < i32::from(self.x) + i32::from(self.width)
            && y < i32::from(self.y) + i32::from(self.height)
    }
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
    pending: Option<(i16, i16)>,
    /// From the last `XdndStatus`.
    quiet: Option<Rect>,
}

impl Over {
    /// Sends a position: the target's old quiet rectangle no longer holds.
    fn position(self, at: (i16, i16)) -> (Self, Request) {
        let over = Self {
            awaiting_status: true,
            pending: None,
            quiet: None,
            ..self
        };
        (
            over,
            Request::Position {
                target: self.target,
                at,
            },
        )
    }

    /// Applies a status; a motion that waited for it goes out now.
    fn answered(self, accepted: bool, quiet: Option<Rect>) -> (Self, Option<Request>) {
        let over = Self {
            accepted,
            awaiting_status: false,
            quiet,
            ..self
        };
        match over.pending {
            Some(at) => {
                let (over, request) = over.position(at);
                (over, Some(request))
            }
            None => (over, None),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Dragging(Option<Over>),
    /// The button is up, but the target has not answered the last position;
    /// the drop waits for it so it lands where the pointer is.
    Releasing(Over),
    /// `XdndDrop` is sent; waiting for `XdndFinished`.
    Dropping(Target),
    Ended,
}

impl State {
    pub(crate) fn new() -> Self {
        State::Dragging(None)
    }

    /// Whether the pointer is inside the rectangle its target said needs no
    /// more positions, so neither a lookup nor a message is due.
    fn is_quiet_at(&self, at: (i16, i16)) -> bool {
        matches!(self, State::Dragging(Some(over))
            if !over.awaiting_status && over.quiet.is_some_and(|rect| rect.contains(at)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The pointer moved to root coordinates `at`; `under` is the aware
    /// window there.
    Moved {
        at: (i16, i16),
        under: Option<Target>,
    },
    Status {
        from: Window,
        accepted: bool,
        quiet: Option<Rect>,
    },
    Released,
    Finished {
        from: Window,
        accepted: bool,
    },
    /// The target never answered.
    TimedOut,
    /// The drag is abandoned: Escape, a stolen grab, an X error, another
    /// drag starting, the window closing.
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Enter(Target),
    Position {
        target: Target,
        at: (i16, i16),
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

fn leave(over: Option<Over>) -> impl Iterator<Item = Request> {
    over.map(|over| Request::Leave(over.target)).into_iter()
}

/// The button is up and the target has said what it thinks of the final
/// position.
fn conclude(over: Over) -> (State, Vec<Request>) {
    let target = over.target;
    match (over.accepted, target.version >= FIRST_VERSION_WITH_FINISHED) {
        (true, true) => (
            State::Dropping(target),
            vec![Request::Drop(target), Request::ArmTimeout],
        ),
        (true, false) => (
            State::Ended,
            vec![Request::Drop(target), Request::Done { delivered: true }],
        ),
        (false, _) => (
            State::Ended,
            vec![Request::Leave(target), Request::Done { delivered: false }],
        ),
    }
}

pub(crate) fn step(state: State, event: Event) -> (State, Vec<Request>) {
    use Request::*;
    match (state, event) {
        (State::Dragging(over), Event::Moved { at, under }) => match (over, under) {
            (Some(over), Some(under)) if over.target == under => {
                if over.awaiting_status {
                    let over = Over {
                        pending: Some(at),
                        ..over
                    };
                    (State::Dragging(Some(over)), vec![])
                } else {
                    let (over, request) = over.position(at);
                    (State::Dragging(Some(over)), vec![request])
                }
            }
            (previous, Some(target)) => {
                let fresh = Over {
                    target,
                    accepted: false,
                    awaiting_status: false,
                    pending: None,
                    quiet: None,
                };
                let (over, position) = fresh.position(at);
                let requests = leave(previous).chain([Enter(target), position]).collect();
                (State::Dragging(Some(over)), requests)
            }
            (previous, None) => (State::Dragging(None), leave(previous).collect()),
        },
        (
            State::Dragging(Some(over)),
            Event::Status {
                from,
                accepted,
                quiet,
            },
        ) if over.target.answers_for(from) => {
            let (over, request) = over.answered(accepted, quiet);
            (State::Dragging(Some(over)), request.into_iter().collect())
        }
        (
            State::Releasing(over),
            Event::Status {
                from,
                accepted,
                quiet,
            },
        ) if over.target.answers_for(from) => match over.answered(accepted, quiet) {
            (over, Some(request)) => (State::Releasing(over), vec![request]),
            (over, None) => conclude(over),
        },
        (State::Dragging(Some(over)), Event::Released) if over.awaiting_status => {
            (State::Releasing(over), vec![ArmTimeout])
        }
        (State::Dragging(Some(over)), Event::Released) => conclude(over),
        (State::Dragging(None), Event::Released) => (State::Ended, vec![Done { delivered: false }]),
        (State::Dragging(over), Event::Cancelled) => (
            State::Ended,
            leave(over).chain([Done { delivered: false }]).collect(),
        ),
        (State::Releasing(over), Event::TimedOut | Event::Cancelled) => (
            State::Ended,
            leave(Some(over))
                .chain([Done { delivered: false }])
                .collect(),
        ),
        (State::Dropping(target), Event::Finished { from, accepted })
            if target.answers_for(from) =>
        {
            (
                State::Ended,
                vec![Done {
                    delivered: accepted,
                }],
            )
        }
        (State::Dropping(_), Event::TimedOut | Event::Cancelled) => {
            (State::Ended, vec![Done { delivered: false }])
        }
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

const DROP_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct XdndSource {
    state: State,
    pub(crate) window: Window,
    root: Window,
    uri_list: Vec<u8>,
    /// The X time of the newest pointer event, for the messages it causes.
    time: u32,
}

impl XdndSource {
    /// Takes `XdndSelection` for `window` (a drag source's first act). The
    /// selection stays ours after the drag ends, so a slow target (or a
    /// version 1 one, which never says it is done) can still read it; the
    /// next drag, or the window closing, replaces it.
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
            &[atoms.XdndActionCopy],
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
            time: CURRENT_TIME,
        })
    }

    /// Whether the drag still steers the pointer; an ended one only serves
    /// the selection.
    pub(crate) fn is_active(&self) -> bool {
        self.state != State::Ended
    }

    pub(crate) fn pointer_moved<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
        at: (i16, i16),
        time: u32,
    ) -> Outcome {
        self.time = time;
        if self.state.is_quiet_at(at) {
            return Outcome::default();
        }
        let under = find_target(conn, atoms, self.root, at);
        self.feed(conn, atoms, Event::Moved { at, under })
    }

    pub(crate) fn released<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
        time: u32,
    ) -> Outcome {
        self.time = time;
        self.feed(conn, atoms, Event::Released)
    }

    pub(crate) fn timed_out<C: Connection>(&mut self, conn: &C, atoms: &XcbAtoms) -> Outcome {
        self.feed(conn, atoms, Event::TimedOut)
    }

    pub(crate) fn cancelled<C: Connection>(&mut self, conn: &C, atoms: &XcbAtoms) -> Outcome {
        self.feed(conn, atoms, Event::Cancelled)
    }

    /// `None` when `message` is not one the source reads.
    pub(crate) fn client_message<C: Connection>(
        &mut self,
        conn: &C,
        atoms: &XcbAtoms,
        message: &ClientMessageEvent,
    ) -> Option<Outcome> {
        let [from, flags, origin, size, _] = message.data.as_data32();
        let event = if message.type_ == atoms.XdndStatus {
            Event::Status {
                from,
                accepted: flags & 1 == 1,
                quiet: Rect::from_status(origin, size),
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

    /// Runs one transition. A request that fails to send abandons the drag
    /// through the same `Cancelled` path (Leave to the target, `Done`), so a
    /// transient X error never strands the target or the pointer.
    fn feed<C: Connection>(&mut self, conn: &C, atoms: &XcbAtoms, event: Event) -> Outcome {
        let mut outcome = Outcome::default();
        let mut next = Some(event);
        while let Some(event) = next.take() {
            let (state, requests) = step(self.state, event);
            self.state = state;
            for request in requests {
                match request {
                    Request::ArmTimeout => outcome.arm_timeout = true,
                    Request::Done { delivered } => outcome.done = Some(delivered),
                    request => {
                        if let Err(error) = self.send(conn, atoms, request) {
                            log::warn!("XDND send failed, abandoning the drag: {error:#}");
                            next = Some(Event::Cancelled);
                        }
                    }
                }
            }
            if conn.flush().is_err() && self.state != State::Ended {
                next = Some(Event::Cancelled);
            }
        }
        outcome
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
            Request::Position { target, at } => {
                let (x, y) = (at.0 as u16 as u32, at.1 as u16 as u32);
                (
                    target,
                    atoms.XdndPosition,
                    [source, 0, x << 16 | y, self.time, atoms.XdndActionCopy],
                )
            }
            Request::Leave(target) => (target, atoms.XdndLeave, [source, 0, 0, 0, 0]),
            Request::Drop(target) => (target, atoms.XdndDrop, [source, 0, self.time, 0, 0]),
            Request::ArmTimeout | Request::Done { .. } => return Ok(()),
        };
        send_message(conn, target, type_, data)
    }
}

fn send_message<C: Connection>(
    conn: &C,
    target: Target,
    type_: Atom,
    data: [u32; 5],
) -> anyhow::Result<()> {
    let message = ClientMessageEvent {
        response_type: CLIENT_MESSAGE_EVENT,
        format: 32,
        sequence: 0,
        window: target.window,
        type_,
        data: ClientMessageData::from(data),
    };
    conn.send_event(false, target.dest, EventMask::NO_EVENT, message)?;
    Ok(())
}

/// The first `XdndAware` window under root coordinates `at`, found by walking
/// the window tree down from `root` (a reparenting window manager's frame is
/// not aware; the client window inside it is). A window that vanishes
/// mid-walk (a menu, a tooltip) means no target here, not a failed drag.
fn find_target<C: Connection>(
    conn: &C,
    atoms: &XcbAtoms,
    root: Window,
    at: (i16, i16),
) -> Option<Target> {
    let mut window = root;
    loop {
        let child = conn
            .translate_coordinates(root, window, at.0, at.1)
            .ok()?
            .reply()
            .ok()?
            .child;
        if child == NONE {
            return None;
        }
        if let Some(target) = aware_target(conn, atoms, child) {
            return Some(target);
        }
        window = child;
    }
}

/// `window` as a drop target: through its `XdndProxy` when that window
/// confirms it (its own `XdndProxy` names itself), whose `XdndAware` then
/// gives the version.
fn aware_target<C: Connection>(conn: &C, atoms: &XcbAtoms, window: Window) -> Option<Target> {
    let word = |window: Window, property: Atom| -> Option<u32> {
        conn.get_property(false, window, property, AtomEnum::ANY, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
    };
    let dest = word(window, atoms.XdndProxy)
        .filter(|&proxy| proxy != window && word(proxy, atoms.XdndProxy) == Some(proxy))
        .unwrap_or(window);
    let version = word(dest, atoms.XdndAware)?;
    Some(Target {
        window,
        dest,
        version: version.min(PROTOCOL_VERSION),
    })
}

/// The drag in flight (or the last one, which keeps serving its selection)
/// and the timer that gives up on a target that never answers. Shared with
/// the timer's callback, so nothing here borrows the whole client.
pub(crate) struct Slot {
    drag: Option<XdndSource>,
    timeout: Option<RegistrationToken>,
    timeout_after: Duration,
    /// Tells the source window its drag ended, whoever ended it.
    on_ended: Rc<dyn Fn(Window)>,
}

pub(crate) type SharedSlot = Rc<RefCell<Slot>>;

impl Slot {
    pub(crate) fn new(on_ended: Rc<dyn Fn(Window)>) -> SharedSlot {
        Rc::new(RefCell::new(Self {
            drag: None,
            timeout: None,
            timeout_after: DROP_TIMEOUT,
            on_ended,
        }))
    }

    pub(crate) fn is_active(&self) -> bool {
        self.drag.as_ref().is_some_and(XdndSource::is_active)
    }

    pub(crate) fn serve_selection_request<C: Connection>(
        &self,
        conn: &C,
        atoms: &XcbAtoms,
        request: &SelectionRequestEvent,
    ) {
        if let Some(drag) = &self.drag
            && let Err(error) = drag.serve_selection_request(conn, atoms, request)
        {
            log::warn!("XDND selection request failed: {error:#}");
        }
    }

    /// The source window is going away: nothing of the drag outlives it.
    pub(crate) fn window_closed(&mut self, loop_handle: &LoopHandle<'static, ()>, window: Window) {
        if self.drag.as_ref().is_some_and(|drag| drag.window == window) {
            self.drag = None;
            if let Some(token) = self.timeout.take() {
                loop_handle.remove(token);
            }
        }
    }
}

/// Starts a drag of `uri_list` from `window`, ending one still in flight
/// first, through the same path as any other end.
pub(crate) fn begin<C: Connection + 'static>(
    slot: &SharedSlot,
    loop_handle: &LoopHandle<'static, ()>,
    conn: &Rc<C>,
    atoms: &XcbAtoms,
    window: Window,
    root: Window,
    uri_list: String,
) -> bool {
    drive(slot, loop_handle, conn, atoms, &mut |drag, conn, atoms| {
        drag.is_active().then(|| drag.cancelled(conn, atoms))
    });
    match XdndSource::start(&**conn, atoms, window, root, uri_list) {
        Ok(drag) => {
            slot.borrow_mut().drag = Some(drag);
            true
        }
        Err(error) => {
            log::warn!("start_external_drag declined: {error:#}");
            false
        }
    }
}

/// Feeds the drag one event (`None`: it was not for the drag) and acts on
/// the outcome: arms or clears the timeout, and tells the window when the
/// drag is over. No borrow of `slot` is held while `feed` or `on_ended` run.
pub(crate) fn drive<C: Connection + 'static>(
    slot: &SharedSlot,
    loop_handle: &LoopHandle<'static, ()>,
    conn: &Rc<C>,
    atoms: &XcbAtoms,
    feed: &mut dyn FnMut(&mut XdndSource, &C, &XcbAtoms) -> Option<Outcome>,
) {
    let Some(mut drag) = slot.borrow_mut().drag.take() else {
        return;
    };
    let outcome = feed(&mut drag, conn, atoms);
    let window = drag.window;
    let mut state = slot.borrow_mut();
    // An ended drag stays: a slow target may still read its selection.
    state.drag = Some(drag);
    let Some(outcome) = outcome else {
        return;
    };
    if outcome.arm_timeout {
        if let Some(token) = state.timeout.take() {
            loop_handle.remove(token);
        }
        let (weak, handle, conn, atoms) = (
            Rc::downgrade(slot),
            loop_handle.clone(),
            conn.clone(),
            *atoms,
        );
        state.timeout = loop_handle
            .insert_source(
                Timer::from_duration(state.timeout_after),
                move |_, (), _| {
                    if let Some(slot) = weak.upgrade() {
                        slot.borrow_mut().timeout = None;
                        drive(&slot, &handle, &conn, &atoms, &mut |drag, conn, atoms| {
                            Some(drag.timed_out(conn, atoms))
                        });
                    }
                    TimeoutAction::Drop
                },
            )
            .ok();
    }
    if outcome.done.is_some() {
        if let Some(token) = state.timeout.take() {
            loop_handle.remove(token);
        }
        let on_ended = state.on_ended.clone();
        drop(state);
        on_ended(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: Target = Target {
        window: 7,
        dest: 7,
        version: 5,
    };
    const OTHER: Target = Target {
        window: 9,
        dest: 9,
        version: 5,
    };

    fn moved(at: (i16, i16), under: Option<Target>) -> Event {
        Event::Moved { at, under }
    }

    fn run(events: &[Event]) -> (State, Vec<Request>) {
        run_from(State::new(), events)
    }

    fn run_from(state: State, events: &[Event]) -> (State, Vec<Request>) {
        events
            .iter()
            .fold((state, vec![]), |(state, mut all), event| {
                let (state, requests) = step(state, *event);
                all.extend(requests);
                (state, all)
            })
    }

    fn position(target: Target, at: (i16, i16)) -> Request {
        Request::Position { target, at }
    }

    fn status(target: Target, accepted: bool) -> Event {
        Event::Status {
            from: target.window,
            accepted,
            quiet: None,
        }
    }

    fn accepted(target: Target) -> Event {
        status(target, true)
    }

    fn finished(target: Target, accepted: bool) -> Event {
        Event::Finished {
            from: target.window,
            accepted,
        }
    }

    fn tail(requests: &[Request], n: usize) -> &[Request] {
        &requests[requests.len() - n..]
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
        let (_, requests) = step(state, accepted(TARGET));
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

    #[test]
    fn releasing_over_an_accepting_target_drops_and_waits_for_finished() {
        let (state, requests) = run(&[
            moved((1, 1), Some(TARGET)),
            accepted(TARGET),
            Event::Released,
        ]);
        assert_eq!(
            tail(&requests, 2),
            [Request::Drop(TARGET), Request::ArmTimeout]
        );
        assert_eq!(state, State::Dropping(TARGET));
        let (state, requests) = step(state, finished(TARGET, true));
        assert_eq!(state, State::Ended);
        assert_eq!(requests, vec![Request::Done { delivered: true }]);
    }

    #[test]
    fn releasing_over_a_refusing_target_leaves_without_dropping() {
        let (state, requests) = run(&[
            moved((1, 1), Some(TARGET)),
            status(TARGET, false),
            Event::Released,
        ]);
        assert_eq!(state, State::Ended);
        assert!(!requests.contains(&Request::Drop(TARGET)));
        assert_eq!(
            tail(&requests, 2),
            [Request::Leave(TARGET), Request::Done { delivered: false }]
        );
    }

    #[test]
    fn releasing_before_the_first_status_waits_for_it_and_drops_if_accepted() {
        let (state, requests) = run(&[moved((1, 1), Some(TARGET)), Event::Released]);
        assert_eq!(tail(&requests, 1), [Request::ArmTimeout]);
        assert!(!requests.contains(&Request::Drop(TARGET)));
        let (state, requests) = step(state, accepted(TARGET));
        assert_eq!(state, State::Dropping(TARGET));
        assert_eq!(requests, vec![Request::Drop(TARGET), Request::ArmTimeout]);
    }

    #[test]
    fn releasing_before_a_refusing_status_leaves() {
        let (state, _) = run(&[moved((1, 1), Some(TARGET)), Event::Released]);
        let (state, requests) = step(state, status(TARGET, false));
        assert_eq!(state, State::Ended);
        assert_eq!(
            requests,
            vec![Request::Leave(TARGET), Request::Done { delivered: false }]
        );
    }

    #[test]
    fn a_release_with_the_newest_motion_unsent_drops_only_after_that_position() {
        let (state, _) = run(&[
            moved((1, 1), Some(TARGET)),
            accepted(TARGET),
            moved((2, 2), Some(TARGET)),
            moved((9, 9), Some(TARGET)),
            Event::Released,
        ]);
        assert!(matches!(state, State::Releasing(_)));
        let (state, requests) = step(state, accepted(TARGET));
        assert_eq!(requests, vec![position(TARGET, (9, 9))]);
        assert!(matches!(state, State::Releasing(_)));
        let (state, requests) = step(state, accepted(TARGET));
        assert_eq!(state, State::Dropping(TARGET));
        assert_eq!(requests, vec![Request::Drop(TARGET), Request::ArmTimeout]);
    }

    #[test]
    fn a_target_that_never_answers_the_last_position_is_left_on_timeout() {
        let (state, _) = run(&[moved((1, 1), Some(TARGET)), Event::Released]);
        let (state, requests) = step(state, Event::TimedOut);
        assert_eq!(state, State::Ended);
        assert_eq!(
            requests,
            vec![Request::Leave(TARGET), Request::Done { delivered: false }]
        );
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
        let (_, requests) = step(state, finished(TARGET, false));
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
            dest: 3,
            version: 1,
        };
        let (state, requests) = run(&[moved((1, 1), Some(old)), accepted(old), Event::Released]);
        assert_eq!(state, State::Ended);
        assert_eq!(
            tail(&requests, 2),
            [Request::Drop(old), Request::Done { delivered: true }]
        );
    }

    #[test]
    fn messages_from_other_windows_are_ignored() {
        let (state, _) = run(&[moved((1, 1), Some(TARGET)), accepted(OTHER)]);
        let (state, requests) = step(state, Event::Released);
        assert!(!requests.contains(&Request::Drop(TARGET)));
        assert!(matches!(state, State::Releasing(_)));
    }

    #[test]
    fn nothing_happens_after_the_drag_ended() {
        let (state, _) = run(&[Event::Released]);
        let (state, requests) = step(state, moved((1, 1), Some(TARGET)));
        assert_eq!((state, requests), (State::Ended, vec![]));
    }

    #[test]
    fn abandoning_a_drag_leaves_the_target_in_every_phase() {
        let leaves = |events: &[Event]| {
            let (state, _) = run(events);
            step(state, Event::Cancelled)
        };
        let hovering = [moved((1, 1), Some(TARGET))];
        let (state, requests) = leaves(&hovering);
        assert_eq!(state, State::Ended);
        assert_eq!(
            requests,
            vec![Request::Leave(TARGET), Request::Done { delivered: false }]
        );
        let releasing = [moved((1, 1), Some(TARGET)), Event::Released];
        assert_eq!(
            leaves(&releasing).1,
            vec![Request::Leave(TARGET), Request::Done { delivered: false }]
        );
        // After Drop the target owns the drag: no Leave, just the end.
        let dropping = [
            moved((1, 1), Some(TARGET)),
            accepted(TARGET),
            Event::Released,
        ];
        assert_eq!(
            leaves(&dropping).1,
            vec![Request::Done { delivered: false }]
        );
        assert_eq!(leaves(&[]).1, vec![Request::Done { delivered: false }]);
    }

    #[test]
    fn a_proxied_target_is_answered_by_its_window_or_its_proxy() {
        let proxied = Target {
            window: 7,
            dest: 8,
            version: 5,
        };
        for from in [7, 8] {
            let (state, _) = run(&[
                moved((1, 1), Some(proxied)),
                Event::Status {
                    from,
                    accepted: true,
                    quiet: None,
                },
            ]);
            let (state, _) = step(state, Event::Released);
            assert_eq!(state, State::Dropping(proxied), "status from {from}");
        }
    }

    #[test]
    fn inside_the_status_rectangle_no_lookup_or_position_is_due() {
        let rect = Rect {
            x: 10,
            y: 10,
            width: 20,
            height: 20,
        };
        let (state, _) = run(&[
            moved((12, 12), Some(TARGET)),
            Event::Status {
                from: TARGET.window,
                accepted: true,
                quiet: Some(rect),
            },
        ]);
        assert!(state.is_quiet_at((29, 29)));
        assert!(!state.is_quiet_at((30, 12)), "the edge is outside");
        assert!(!state.is_quiet_at((9, 12)));
        // Once a position goes out the old rectangle no longer holds.
        let (state, _) = step(state, moved((35, 12), Some(TARGET)));
        assert!(!state.is_quiet_at((20, 20)));
    }

    #[test]
    fn an_empty_status_rectangle_means_always_send() {
        assert_eq!(Rect::from_status(10 << 16 | 10, 0), None);
        assert_eq!(
            Rect::from_status(10 << 16 | 12, 3 << 16 | 4),
            Some(Rect {
                x: 10,
                y: 12,
                width: 3,
                height: 4
            })
        );
    }

    /// The protocol against a real X server: a private Xvfb, a second
    /// client acting as the drop target, and the source driven through
    /// [`Slot`], the same wiring the client uses.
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
            time::Instant,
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

            fn kill(&mut self) {
                self.child.kill().ok();
                self.child.wait().ok();
            }
        }

        impl Drop for Server {
            fn drop(&mut self) {
                self.kill();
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

        /// A 200x200 window at the root's origin that logs what it receives.
        /// Plain, it is `XdndAware` (v5) itself; proxied, only its
        /// `XdndProxy` points at an unmapped aware window, so a source that
        /// ignores proxies finds no target at all.
        fn spawn_target(server: &Server, behaviour: Behaviour, proxied: bool) -> DropTarget {
            let (conn, atoms) = server.connect();
            let root = conn.setup().roots[0].root;
            let make_window = |size: u16| {
                let window = conn.generate_id().unwrap();
                conn.create_window(
                    0,
                    window,
                    root,
                    0,
                    0,
                    size,
                    size,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    0,
                    &CreateWindowAux::new(),
                )
                .unwrap();
                window
            };
            let window = make_window(200);
            let set = |window: Window, property: Atom, value: u32| {
                conn.change_property32(
                    PropMode::REPLACE,
                    window,
                    property,
                    AtomEnum::ATOM,
                    &[value],
                )
                .unwrap();
            };
            if proxied {
                let proxy = make_window(10);
                set(proxy, atoms.XdndAware, 5);
                set(proxy, atoms.XdndProxy, proxy);
                set(window, atoms.XdndProxy, proxy);
            } else {
                set(window, atoms.XdndAware, 5);
            }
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
            let send_to = |source: Window, type_: Atom, data: [u32; 5]| {
                let target = Target {
                    window: source,
                    dest: source,
                    version: 5,
                };
                send_message(&conn, target, type_, data).unwrap();
                conn.flush().unwrap();
            };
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
                            let action = if data[4] == atoms.XdndActionCopy {
                                "copy"
                            } else {
                                "other"
                            };
                            log.send(format!(
                                "position {},{} {action} t={}",
                                data[2] >> 16,
                                data[2] & 0xffff,
                                data[3]
                            ))
                            .ok();
                            let accept = behaviour != Behaviour::Refuse;
                            // Status: accepted, and no more positions while the
                            // pointer stays in the window's 200x200 rectangle.
                            send_to(
                                source,
                                atoms.XdndStatus,
                                [
                                    window,
                                    accept as u32,
                                    0,
                                    200 << 16 | 200,
                                    if accept { data[4] } else { NONE },
                                ],
                            );
                        } else if message.type_ == atoms.XdndLeave {
                            log.send("leave".into()).ok();
                        } else if message.type_ == atoms.XdndDrop {
                            log.send(format!("drop t={}", data[2])).ok();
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
                            send_to(
                                source,
                                atoms.XdndFinished,
                                [window, 1, atoms.XdndActionCopy, 0, 0],
                            );
                        }
                    }
                    _ => {}
                }
            }
        }

        const URIS: &str = "file:///tmp/a%20b.txt\r\nfile:///tmp/c.txt\r\n";
        const MOVE_TIME: u32 = 1000;
        const RELEASE_TIME: u32 = 1002;

        /// A source window and the wiring the client gives it: a [`Slot`] on
        /// a calloop loop, which the pump dispatches as the app's loop would.
        struct Source {
            conn: Rc<RustConnection>,
            atoms: XcbAtoms,
            slot: SharedSlot,
            event_loop: calloop::EventLoop<'static, ()>,
            ended: Rc<RefCell<Vec<Window>>>,
            window: Window,
            root: Window,
        }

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
            let ended = Rc::new(RefCell::new(vec![]));
            let slot = Slot::new({
                let ended = ended.clone();
                Rc::new(move |window| ended.borrow_mut().push(window))
            });
            let source = Source {
                conn: Rc::new(conn),
                atoms,
                slot,
                event_loop: calloop::EventLoop::try_new().unwrap(),
                ended,
                window,
                root,
            };
            assert!(source.begin());
            source
        }

        impl Source {
            fn begin(&self) -> bool {
                begin(
                    &self.slot,
                    &self.event_loop.handle(),
                    &self.conn,
                    &self.atoms,
                    self.window,
                    self.root,
                    URIS.into(),
                )
            }

            fn drive(
                &self,
                feed: &mut dyn FnMut(
                    &mut XdndSource,
                    &RustConnection,
                    &XcbAtoms,
                ) -> Option<Outcome>,
            ) {
                drive(
                    &self.slot,
                    &self.event_loop.handle(),
                    &self.conn,
                    &self.atoms,
                    feed,
                );
            }

            fn moved(&self, at: (i16, i16)) {
                self.drive(&mut |drag, conn, atoms| {
                    Some(drag.pointer_moved(conn, atoms, at, MOVE_TIME))
                });
            }

            fn released(&self) {
                self.drive(&mut |drag, conn, atoms| Some(drag.released(conn, atoms, RELEASE_TIME)));
            }

            fn cancel(&self) {
                self.drive(&mut |drag, conn, atoms| Some(drag.cancelled(conn, atoms)));
            }

            fn ended(&self) -> Vec<Window> {
                self.ended.borrow().clone()
            }

            fn is_active(&self) -> bool {
                self.slot.borrow().is_active()
            }

            /// The target has answered the last position.
            fn is_answered(&self) -> bool {
                matches!(
                    self.slot.borrow().drag.as_ref().map(|drag| drag.state),
                    Some(State::Dragging(Some(over))) if !over.awaiting_status
                )
            }

            /// Handles incoming events and timers as the client's loop would
            /// until `until` holds or `wait` is up.
            fn pump(&mut self, wait: Duration, until: impl Fn(&Source) -> bool) {
                let deadline = Instant::now() + wait;
                while !until(self) && Instant::now() < deadline {
                    while let Some(event) = self.conn.poll_for_event().unwrap() {
                        match event {
                            XEvent::ClientMessage(message) => {
                                self.drive(&mut |drag, conn, atoms| {
                                    drag.client_message(conn, atoms, &message)
                                })
                            }
                            XEvent::SelectionRequest(request) => self
                                .slot
                                .borrow()
                                .serve_selection_request(&*self.conn, &self.atoms, &request),
                            _ => {}
                        }
                    }
                    let mut state = ();
                    self.event_loop
                        .dispatch(Some(Duration::from_millis(2)), &mut state)
                        .unwrap();
                }
            }

            /// Drags to (50, 50) and lets the target answer.
            fn hover(&mut self, target: &DropTarget) -> Vec<String> {
                let mut seen = vec![];
                self.moved((50, 50));
                wait_for(target, &mut seen, "position");
                self.pump(Duration::from_secs(5), Source::is_answered);
                seen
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

        fn pos(at: &str) -> String {
            format!("position {at} copy t={MOVE_TIME}")
        }

        fn full_drop_log(extra_positions: &[&str]) -> Vec<String> {
            let mut log = vec!["enter v5 text/uri-list".to_string(), pos("50,50")];
            log.extend(extra_positions.iter().map(|at| pos(at)));
            log.push(format!("drop t={RELEASE_TIME}"));
            log.push(format!("data {URIS:?}"));
            log
        }

        #[test]
        fn a_drop_hands_the_target_the_uris_and_the_window_is_told_it_ended() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let mut source = start_source(&server);
            let mut seen = source.hover(&target);

            source.released();
            assert!(source.is_active(), "the drop is not over until Finished");
            assert_eq!(source.ended(), Vec::<Window>::new());
            source.pump(Duration::from_secs(5), |source| !source.ended().is_empty());
            wait_for(&target, &mut seen, "data");
            drain(&target, &mut seen);

            assert_eq!(seen, full_drop_log(&[]));
            assert_eq!(source.ended(), vec![source.window]);
            assert!(!source.is_active());
            assert!(
                source.slot.borrow().timeout.is_none(),
                "Finished clears the give-up timer"
            );
            let owner = source
                .conn
                .get_selection_owner(source.atoms.XdndSelection)
                .unwrap()
                .reply()
                .unwrap()
                .owner;
            assert_eq!(
                owner, source.window,
                "a slow target can still read the selection after the drag"
            );
        }

        #[test]
        fn motion_inside_the_status_rectangle_sends_no_more_positions() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let mut source = start_source(&server);
            let mut seen = source.hover(&target);
            for at in [(60, 60), (70, 70), (199, 199)] {
                source.moved(at);
            }
            source.pump(Duration::from_millis(150), |_| false);
            drain(&target, &mut seen);
            assert_eq!(
                seen,
                vec!["enter v5 text/uri-list".to_string(), pos("50,50")]
            );
        }

        #[test]
        fn a_release_drops_at_the_pointer_not_at_the_last_answered_position() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let mut source = start_source(&server);
            let mut seen = vec![];
            source.moved((50, 50));
            wait_for(&target, &mut seen, "position");
            // The status has not been read yet: these wait, the newest wins.
            source.moved((60, 60));
            source.moved((70, 70));
            source.released();
            source.pump(Duration::from_secs(5), |source| !source.ended().is_empty());
            wait_for(&target, &mut seen, "data");
            drain(&target, &mut seen);
            // The position that waited goes out with the release's time.
            let mut expected = full_drop_log(&[]);
            expected.insert(2, format!("position 70,70 copy t={RELEASE_TIME}"));
            assert_eq!(seen, expected);
        }

        #[test]
        fn a_proxied_target_is_reached_through_its_proxy() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, true);
            let mut source = start_source(&server);
            let mut seen = source.hover(&target);
            source.released();
            source.pump(Duration::from_secs(5), |source| !source.ended().is_empty());
            wait_for(&target, &mut seen, "data");
            drain(&target, &mut seen);
            assert_eq!(seen, full_drop_log(&[]));
        }

        #[test]
        fn a_target_that_refuses_gets_a_leave_and_no_drop() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Refuse, false);
            let mut source = start_source(&server);
            let mut seen = source.hover(&target);

            source.released();
            assert_eq!(source.ended(), vec![source.window]);
            wait_for(&target, &mut seen, "leave");
            assert_eq!(seen.last().map(String::as_str), Some("leave"));
            assert!(!seen.iter().any(|line| line.starts_with("drop")));
        }

        #[test]
        fn a_target_that_never_finishes_is_given_up_on_by_the_timer() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::NeverFinish, false);
            let mut source = start_source(&server);
            source.slot.borrow_mut().timeout_after = Duration::from_millis(100);
            let mut seen = source.hover(&target);

            source.released();
            source.pump(Duration::from_secs(5), |source| !source.ended().is_empty());
            wait_for(&target, &mut seen, "data");
            assert!(seen.iter().any(|line| line.starts_with("data")));
            assert_eq!(source.ended(), vec![source.window]);
            assert!(source.slot.borrow().timeout.is_none());
        }

        #[test]
        fn releasing_over_no_target_sends_nothing() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let source = start_source(&server);
            source.moved((500, 400));
            source.released();
            assert_eq!(source.ended(), vec![source.window]);
            std::thread::sleep(Duration::from_millis(100));
            let mut seen = vec![];
            drain(&target, &mut seen);
            assert_eq!(seen, Vec::<String>::new());
        }

        #[test]
        fn abandoning_a_drag_leaves_the_target() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let mut source = start_source(&server);
            let mut seen = source.hover(&target);
            source.cancel();
            assert_eq!(source.ended(), vec![source.window]);
            wait_for(&target, &mut seen, "leave");
            assert_eq!(seen.last().map(String::as_str), Some("leave"));
        }

        #[test]
        fn starting_a_drag_ends_the_one_in_flight_first() {
            let server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let mut source = start_source(&server);
            let mut seen = source.hover(&target);
            assert!(source.begin());
            assert_eq!(source.ended(), vec![source.window], "the old drag ended");
            wait_for(&target, &mut seen, "leave");
            assert_eq!(seen.last().map(String::as_str), Some("leave"));
            assert!(source.is_active(), "and the new one runs");
        }

        #[test]
        fn a_window_that_vanishes_under_the_pointer_is_no_target() {
            let server = Server::start();
            let (conn, atoms) = server.connect();
            // The walk's first reply is an X error, as when a menu is
            // destroyed mid-walk.
            assert_eq!(find_target(&conn, &atoms, 0x00de_ad00, (1, 1)), None);
        }

        #[test]
        fn a_dead_connection_abandons_the_drag_instead_of_stranding_it() {
            let mut server = Server::start();
            let target = spawn_target(&server, Behaviour::Accept, false);
            let mut source = start_source(&server);
            source.hover(&target);
            server.kill();
            source.moved((500, 400));
            assert_eq!(source.ended(), vec![source.window]);
            assert!(!source.is_active());
            drop(target);
        }
    }
}
