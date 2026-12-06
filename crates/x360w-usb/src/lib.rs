//! User-space USB transport for the Xbox 360 Wireless Receiver.
//!
//! macOS ships no driver for the receiver, so the device is left unconfigured and
//! unclaimed. That lets a normal (non-sandboxed) process select its configuration,
//! claim the four controller interfaces and talk to them directly through IOKit
//! (via [`nusb`]) without a kext, a DriverKit extension or any entitlement.
//!
//! [`Receiver::open`] spawns one thread per controller slot. Each thread owns its
//! interface's endpoints, parses packets with [`x360w_protocol`] and forwards
//! de-duplicated [`Event`]s over a channel. Consumers poll [`Receiver::try_event`]
//! (for example once per frame) and send [`SlotCommand`]s back.

use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use nusb::{
    descriptors::TransferType,
    transfer::{In, Interrupt, Out},
    Interface, MaybeFuture,
};
pub use x360w_protocol as protocol;
use x360w_protocol::{
    inquiry_command, led_command, parse_packet, power_off_command, rumble_command, Buttons, Led,
    PadState, POWEROFF_HOLD_SECS, SLOT_COUNT, SLOT_INTERFACE_CLASS, SLOT_INTERFACE_PROTOCOL,
    SLOT_INTERFACE_SUBCLASS,
};

/// Something that happened on the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A controller turned on / synced on `slot` (0–3).
    ControllerConnected { slot: usize },
    /// The controller on `slot` turned off or lost its link.
    ControllerDisconnected { slot: usize },
    /// New input state for `slot`. Only sent when it differs from the previous state.
    State { slot: usize, state: PadState },
    /// The receiver stopped responding (unplugged, or claimed by another process).
    /// No further events follow; drop the [`Receiver`] and open again.
    ReceiverLost,
}

/// A request sent to one controller slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotCommand {
    /// Motor speeds, 0–255. `strong` is the left (low-frequency) motor.
    Rumble { strong: u8, weak: u8 },
    /// Ring-of-light pattern.
    Led(Led),
    /// Turn the controller off.
    PowerOff,
}

/// Errors from [`Receiver::open`].
#[derive(Debug)]
pub enum Error {
    /// No supported receiver is plugged in.
    NotFound,
    /// The receiver was found but has no controller interfaces in its configuration.
    NoSlots,
    /// A USB operation failed. `context` says which.
    Usb {
        context: &'static str,
        source: nusb::Error,
    },
    /// A descriptor or endpoint was not what the protocol expects.
    Descriptor(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => write!(f, "no Xbox 360 wireless receiver found"),
            Error::NoSlots => write!(f, "receiver exposes no controller interfaces"),
            Error::Usb { context, source } => write!(f, "{context}: {source}"),
            Error::Descriptor(msg) => write!(f, "unexpected descriptor: {msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Usb { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn usb(context: &'static str) -> impl FnOnce(nusb::Error) -> Error {
    move |source| Error::Usb { context, source }
}

/// Returns true if a supported receiver is currently plugged in.
pub fn receiver_present() -> bool {
    nusb::list_devices()
        .wait()
        .map(|mut it| it.any(|d| protocol::is_receiver(d.vendor_id(), d.product_id())))
        .unwrap_or(false)
}

/// Interrupt endpoints of one controller slot interface.
struct SlotEndpoints {
    interface_number: u8,
    ep_in: u8,
    ep_out: u8,
}

/// An open receiver. Dropping it stops the slot threads and releases the device.
pub struct Receiver {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    commands: Vec<mpsc::Sender<SlotCommand>>,
    events: mpsc::Receiver<Event>,
    slot_count: usize,
}

impl Receiver {
    /// Opens the first supported receiver, configures it and claims its controller slots.
    pub fn open() -> Result<Self, Error> {
        let info = nusb::list_devices()
            .wait()
            .map_err(usb("list USB devices"))?
            .find(|d| protocol::is_receiver(d.vendor_id(), d.product_id()))
            .ok_or(Error::NotFound)?;
        let device = info.open().wait().map_err(usb("open receiver"))?;

        // With no driver bound, macOS leaves the device unconfigured.
        if device.active_configuration().is_err() {
            device
                .set_configuration(1)
                .wait()
                .map_err(usb("set configuration"))?;
        }
        let config = device
            .active_configuration()
            .map_err(|e| Error::Descriptor(format!("no active configuration: {e}")))?;

        let mut slots = Vec::new();
        for alt in config.interface_alt_settings() {
            if alt.alternate_setting() != 0
                || alt.class() != SLOT_INTERFACE_CLASS
                || alt.subclass() != SLOT_INTERFACE_SUBCLASS
                || alt.protocol() != SLOT_INTERFACE_PROTOCOL
            {
                continue;
            }
            let interrupt = |dir_in: bool| {
                alt.endpoints()
                    .find(|e| {
                        e.transfer_type() == TransferType::Interrupt
                            && (e.address() & 0x80 != 0) == dir_in
                    })
                    .map(|e| e.address())
            };
            let (Some(ep_in), Some(ep_out)) = (interrupt(true), interrupt(false)) else {
                return Err(Error::Descriptor(format!(
                    "interface {} lacks interrupt endpoints",
                    alt.interface_number()
                )));
            };
            slots.push(SlotEndpoints {
                interface_number: alt.interface_number(),
                ep_in,
                ep_out,
            });
        }
        if slots.is_empty() {
            return Err(Error::NoSlots);
        }
        slots.truncate(SLOT_COUNT);

        // Claim every slot before starting threads so a failure leaves nothing running.
        let mut claimed = Vec::with_capacity(slots.len());
        for s in slots {
            let iface = device
                .claim_interface(s.interface_number)
                .wait()
                .map_err(usb("claim controller interface"))?;
            claimed.push((iface, s));
        }

        // X360W_TRACE=1 dumps every inbound packet to stderr.
        let trace = std::env::var_os("X360W_TRACE").is_some_and(|v| v != "0");
        let stop = Arc::new(AtomicBool::new(false));
        let lost = Arc::new(AtomicBool::new(false));
        let (event_tx, events) = mpsc::channel();
        let slot_count = claimed.len();
        let mut threads = Vec::with_capacity(slot_count);
        let mut commands = Vec::with_capacity(slot_count);
        for (slot, (iface, eps)) in claimed.into_iter().enumerate() {
            let (cmd_tx, cmd_rx) = mpsc::channel();
            commands.push(cmd_tx);
            let worker = SlotWorker {
                slot,
                iface,
                eps,
                commands: cmd_rx,
                events: event_tx.clone(),
                stop: stop.clone(),
                lost: lost.clone(),
                trace,
            };
            let handle = std::thread::Builder::new()
                .name(format!("x360w-slot{slot}"))
                .spawn(move || worker.run())
                .expect("spawn slot thread");
            threads.push(handle);
        }

        Ok(Self {
            stop,
            threads,
            commands,
            events,
            slot_count,
        })
    }

    /// Number of controller slots (normally 4).
    pub fn slot_count(&self) -> usize {
        self.slot_count
    }

    /// Returns the next pending event, if any. Never blocks.
    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Waits up to `timeout` for the next event.
    pub fn wait_event(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Queues a command for `slot`. Ignored if the slot does not exist.
    pub fn send(&self, slot: usize, command: SlotCommand) {
        if let Some(tx) = self.commands.get(slot) {
            let _ = tx.send(command);
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

const IN_BUFFER_LEN: usize = 32;
const IN_TRANSFERS: usize = 4;
const POLL: Duration = Duration::from_millis(20);
const OUT_TIMEOUT: Duration = Duration::from_millis(100);

struct SlotWorker {
    slot: usize,
    iface: Interface,
    eps: SlotEndpoints,
    commands: mpsc::Receiver<SlotCommand>,
    events: mpsc::Sender<Event>,
    stop: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
    trace: bool,
}

impl SlotWorker {
    fn run(self) {
        let slot = self.slot;
        let (Ok(mut ep_in), Ok(mut ep_out)) = (
            self.iface.endpoint::<Interrupt, In>(self.eps.ep_in),
            self.iface.endpoint::<Interrupt, Out>(self.eps.ep_out),
        ) else {
            self.report_lost();
            return;
        };

        // Writes one command and waits for *its* completion. On timeout the transfer
        // is cancelled and reaped, so a late completion can't be mistaken for the
        // next command's result.
        let send = |ep: &mut nusb::Endpoint<Interrupt, Out>, cmd: [u8; 12]| -> bool {
            ep.submit(cmd.to_vec().into());
            match ep.wait_next_complete(OUT_TIMEOUT) {
                Some(c) => c.status.is_ok(),
                None => {
                    ep.cancel_all();
                    while ep.pending() > 0 && ep.wait_next_complete(OUT_TIMEOUT).is_some() {}
                    false
                }
            }
        };

        let t0 = Instant::now();
        let mut tracker = SlotTracker::default();
        send(&mut ep_out, inquiry_command());
        for _ in 0..IN_TRANSFERS {
            let buf = ep_in.allocate(IN_BUFFER_LEN);
            ep_in.submit(buf);
        }

        while !self.stop.load(Ordering::Relaxed) {
            // Outgoing: coalesce queued rumble so a per-frame caller can't build a backlog.
            let mut rumble = None;
            let mut others = Vec::new();
            while let Ok(cmd) = self.commands.try_recv() {
                match cmd {
                    SlotCommand::Rumble { .. } => rumble = Some(cmd),
                    _ => others.push(cmd),
                }
            }
            for cmd in others.into_iter().chain(rumble) {
                let bytes = match cmd {
                    SlotCommand::Rumble { strong, weak } => rumble_command(strong, weak),
                    SlotCommand::Led(led) => led_command(led),
                    SlotCommand::PowerOff => power_off_command(),
                };
                send(&mut ep_out, bytes);
            }

            // Incoming.
            if let Some(c) = ep_in.wait_next_complete(POLL) {
                if c.status.is_err() {
                    self.report_lost();
                    return;
                }
                let data = &c.buffer[..c.actual_len];
                if self.trace {
                    let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
                    eprintln!(
                        "[x360w {:8.3}] slot{slot} in  {}",
                        t0.elapsed().as_secs_f64(),
                        hex.join(" ")
                    );
                }
                let packet = parse_packet(data);
                for action in tracker.apply(packet, Instant::now()) {
                    match action {
                        // Honour "no events after ReceiverLost" even if another slot
                        // thread failed while this one held a completed transfer.
                        Action::Emit(_) if self.lost.load(Ordering::Relaxed) => {}
                        Action::Emit(e) => {
                            let _ = self.events.send(e.with_slot(slot));
                        }
                        Action::IdentifyLed => {
                            send(&mut ep_out, led_command(Led::for_slot(slot)));
                        }
                    }
                }
                ep_in.submit(c.buffer);
            }

            // Checked every iteration: the receiver keeps sending non-state packets
            // while Guide is held still, so neither "state arrived" nor "timed out"
            // is a reliable trigger on its own.
            if tracker.poweroff_due(Instant::now()) {
                if self.trace {
                    eprintln!(
                        "[x360w {:8.3}] slot{slot} guide held {POWEROFF_HOLD_SECS}s: power off",
                        t0.elapsed().as_secs_f64()
                    );
                }
                send(&mut ep_out, power_off_command());
            }
        }

        // Leave the pad quiet when we let go of it.
        if tracker.present {
            send(&mut ep_out, rumble_command(0, 0));
        }
    }

    /// Only the first thread to fail reports the loss.
    fn report_lost(&self) {
        if !self.lost.swap(true, Ordering::Relaxed) {
            let _ = self.events.send(Event::ReceiverLost);
        }
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Slot-relative event produced by [`SlotTracker`]; the worker adds the slot number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotEvent {
    Connected,
    Disconnected,
    State(PadState),
}

impl SlotEvent {
    fn with_slot(self, slot: usize) -> Event {
        match self {
            SlotEvent::Connected => Event::ControllerConnected { slot },
            SlotEvent::Disconnected => Event::ControllerDisconnected { slot },
            SlotEvent::State(state) => Event::State { slot, state },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Emit(SlotEvent),
    IdentifyLed,
}

/// Per-slot state machine, kept free of USB so it can be unit tested.
#[derive(Default)]
struct SlotTracker {
    present: bool,
    last: Option<PadState>,
    guide_down_since: Option<Instant>,
}

impl SlotTracker {
    fn apply(&mut self, packet: protocol::Packet, now: Instant) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(p) = packet.presence {
            if p.controller && !self.present {
                self.present = true;
                out.push(Action::Emit(SlotEvent::Connected));
                out.push(Action::IdentifyLed);
            } else if !p.controller && self.present {
                self.present = false;
                self.last = None;
                self.guide_down_since = None;
                out.push(Action::Emit(SlotEvent::Disconnected));
            }
        }
        if let Some(state) = packet.state {
            // A pad that was already on when we opened the receiver may send state first.
            if !self.present {
                self.present = true;
                out.push(Action::Emit(SlotEvent::Connected));
                out.push(Action::IdentifyLed);
            }
            if self.last != Some(state) {
                self.last = Some(state);
                out.push(Action::Emit(SlotEvent::State(state)));
            }
            if state.buttons.contains(Buttons::GUIDE) {
                self.guide_down_since.get_or_insert(now);
            } else {
                self.guide_down_since = None;
            }
        }
        out
    }

    /// True once the Guide button has been held for [`POWEROFF_HOLD_SECS`].
    /// Fires once per hold.
    fn poweroff_due(&mut self, now: Instant) -> bool {
        match self.guide_down_since {
            Some(t) if self.present && now.duration_since(t).as_secs() >= POWEROFF_HOLD_SECS => {
                self.guide_down_since = None;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{Packet, Presence};

    fn presence(controller: bool) -> Packet {
        Packet {
            presence: Some(Presence {
                controller,
                headset: false,
            }),
            state: None,
        }
    }

    fn state(buttons: u16) -> Packet {
        Packet {
            presence: None,
            state: Some(PadState {
                buttons: Buttons(buttons),
                ..Default::default()
            }),
        }
    }

    #[test]
    fn tracker_sequences() {
        use Action::*;
        use SlotEvent::*;
        let s = |b: u16| PadState {
            buttons: Buttons(b),
            ..Default::default()
        };
        type Case = (&'static str, Vec<Packet>, Vec<Vec<Action>>);
        let cases: Vec<Case> = vec![
            (
                "connect then disconnect",
                vec![presence(true), presence(false)],
                vec![vec![Emit(Connected), IdentifyLed], vec![Emit(Disconnected)]],
            ),
            (
                "repeated presence is idempotent",
                vec![presence(false), presence(true), presence(true)],
                vec![vec![], vec![Emit(Connected), IdentifyLed], vec![]],
            ),
            (
                "state before presence implies connected",
                vec![state(Buttons::A)],
                vec![vec![
                    Emit(Connected),
                    IdentifyLed,
                    Emit(State(s(Buttons::A))),
                ]],
            ),
            (
                "duplicate state is suppressed",
                vec![presence(true), state(0), state(0), state(Buttons::B)],
                vec![
                    vec![Emit(Connected), IdentifyLed],
                    vec![Emit(State(s(0)))],
                    vec![],
                    vec![Emit(State(s(Buttons::B)))],
                ],
            ),
            (
                "state resent after reconnect",
                vec![state(0), presence(false), presence(true), state(0)],
                vec![
                    vec![Emit(Connected), IdentifyLed, Emit(State(s(0)))],
                    vec![Emit(Disconnected)],
                    vec![Emit(Connected), IdentifyLed],
                    vec![Emit(State(s(0)))],
                ],
            ),
        ];
        for (name, packets, want) in cases {
            let mut t = SlotTracker::default();
            let now = Instant::now();
            let got: Vec<_> = packets.into_iter().map(|p| t.apply(p, now)).collect();
            assert_eq!(got, want, "case: {name}");
        }
    }

    #[test]
    fn guide_hold_powers_off_once() {
        let mut t = SlotTracker::default();
        let t0 = Instant::now();
        let hold = Duration::from_secs(POWEROFF_HOLD_SECS);
        t.apply(state(Buttons::GUIDE), t0);
        assert!(
            !t.poweroff_due(t0 + hold - Duration::from_millis(1)),
            "too early"
        );
        assert!(t.poweroff_due(t0 + hold), "due at threshold");
        assert!(!t.poweroff_due(t0 + hold * 2), "fires once per hold");
    }

    #[test]
    fn guide_release_cancels_poweroff() {
        let mut t = SlotTracker::default();
        let t0 = Instant::now();
        t.apply(state(Buttons::GUIDE), t0);
        t.apply(state(0), t0 + Duration::from_secs(1));
        assert!(!t.poweroff_due(t0 + Duration::from_secs(POWEROFF_HOLD_SECS * 2)));
    }

    #[test]
    fn guide_hold_survives_non_state_packets() {
        // Filler packets (e.g. `00 00 00 f0 ..`) between state reports must not
        // reset or block the hold timer.
        let mut t = SlotTracker::default();
        let t0 = Instant::now();
        t.apply(state(Buttons::GUIDE), t0);
        for i in 1..50 {
            t.apply(Packet::default(), t0 + Duration::from_millis(i * 100));
        }
        assert!(t.poweroff_due(t0 + Duration::from_secs(POWEROFF_HOLD_SECS)));
    }
}
