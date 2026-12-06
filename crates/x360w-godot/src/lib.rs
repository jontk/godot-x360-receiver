//! GDExtension that turns Xbox 360 Wireless Receiver controllers into Godot joypad input.
//!
//! Add an `Xbox360Receiver` node (the addon's plugin registers one as the
//! `X360Receiver` autoload). At runtime it claims the receiver over USB and feeds
//! `InputEventJoypadButton` / `InputEventJoypadMotion` events into
//! `Input.parse_input_event`, so InputMap actions, `Input.is_action_pressed`,
//! `Input.get_joy_axis` and `_input` handlers work unchanged.
//!
//! The receiver is never opened inside the editor: the editor process and the game
//! process would otherwise race for the device.

pub mod mapping;

use godot::{
    classes::{
        node::ProcessMode, Engine, INode, Input, InputEventJoypadButton, InputEventJoypadMotion,
        Node,
    },
    prelude::*,
};
use x360w_protocol::{Buttons, Led, PadState, SLOT_COUNT};
use x360w_usb::{Event, Receiver, SlotCommand};

use mapping::Change;

struct X360wExtension;

#[gdextension]
unsafe impl ExtensionLibrary for X360wExtension {}

#[derive(Default, Clone, Copy)]
struct Slot {
    /// Last state reported to Godot; `None` while disconnected.
    state: Option<PadState>,
    /// Seconds of vibration left; negative = until stopped; `None` = off.
    vibration_left: Option<f64>,
}

/// Reads Xbox 360 wireless controllers through the USB receiver and injects them as joypads.
#[derive(GodotClass)]
#[class(base = Node)]
pub struct Xbox360Receiver {
    base: Base<Node>,

    /// Open the receiver automatically in `_ready` (never in the editor).
    #[export]
    auto_start: bool,
    /// Godot device id used for slot 0; slots 1–3 follow. Keep clear of native joypads.
    /// Changing it while pads are connected releases their input on the old ids first.
    #[export]
    #[var(set)]
    device_id_base: i32,
    /// Seconds between attempts to (re)open the receiver while it is missing.
    #[export]
    reconnect_interval: f64,

    receiver: Option<Receiver>,
    wanted: bool,
    retry_in: f64,
    last_error: GString,
    slots: [Slot; SLOT_COUNT],
}

#[godot_api]
impl INode for Xbox360Receiver {
    fn init(base: Base<Node>) -> Self {
        Self {
            base,
            auto_start: true,
            device_id_base: 8,
            reconnect_interval: 2.0,
            receiver: None,
            wanted: false,
            retry_in: 0.0,
            last_error: GString::new(),
            slots: [Slot::default(); SLOT_COUNT],
        }
    }

    fn ready(&mut self) {
        // Input must keep flowing while the tree is paused (pause menus), unless the
        // user picked a process mode explicitly.
        if self.base().get_process_mode() == ProcessMode::INHERIT {
            self.base_mut().set_process_mode(ProcessMode::ALWAYS);
        }
        if Engine::singleton().is_editor_hint() {
            return;
        }
        if self.auto_start {
            self.start();
        }
    }

    fn process(&mut self, delta: f64) {
        if self.wanted && self.receiver.is_none() {
            self.retry_in -= delta;
            if self.retry_in <= 0.0 {
                self.retry_in = self.reconnect_interval;
                self.try_open();
            }
        }
        self.drain_events();
        self.tick_vibration(delta);
    }

    fn exit_tree(&mut self) {
        self.stop();
    }
}

#[godot_api]
impl Xbox360Receiver {
    /// Emitted when the USB receiver is opened.
    #[signal]
    fn receiver_connected();
    /// Emitted when the USB receiver is lost or closed.
    #[signal]
    fn receiver_disconnected();
    /// Emitted when a controller turns on. `device` is the Godot joypad device id.
    #[signal]
    fn controller_connected(slot: i64, device: i64);
    /// Emitted when a controller turns off or loses its link.
    #[signal]
    fn controller_disconnected(slot: i64, device: i64);

    /// Starts using the receiver, retrying every `reconnect_interval` until it appears.
    /// Returns true if it was opened immediately.
    #[func]
    fn start(&mut self) -> bool {
        self.wanted = true;
        if self.receiver.is_none() {
            self.try_open();
            self.retry_in = self.reconnect_interval;
        }
        self.receiver.is_some()
    }

    /// Releases the receiver and resets every controller to neutral.
    #[func]
    fn stop(&mut self) {
        self.wanted = false;
        self.close();
    }

    #[func]
    fn set_device_id_base(&mut self, base: i32) {
        if base == self.device_id_base {
            return;
        }
        let states: Vec<Option<PadState>> = self.slots.iter().map(|s| s.state).collect();
        for (i, st) in states.iter().enumerate() {
            if st.is_some() {
                self.apply(i, None);
            }
        }
        self.device_id_base = base;
        for (i, st) in states.into_iter().enumerate() {
            if st.is_some() {
                self.apply(i, st);
            }
        }
    }

    #[func]
    fn is_receiver_open(&self) -> bool {
        self.receiver.is_some()
    }

    /// The last error from opening the receiver, or "".
    #[func]
    fn get_last_error(&self) -> GString {
        self.last_error.clone()
    }

    #[func]
    fn is_controller_connected(&self, slot: i64) -> bool {
        self.slot(slot).is_some_and(|s| s.state.is_some())
    }

    /// Godot joypad device id for `slot`, or -1 if `slot` is not 0–3.
    #[func]
    fn get_device_id(&self, slot: i64) -> i64 {
        match self.slot_index(slot) {
            Some(i) => self.device_id_base as i64 + i as i64,
            None => -1,
        }
    }

    /// Slot for a Godot device id, or -1 if the device isn't one of ours.
    #[func]
    fn get_slot_for_device(&self, device: i64) -> i64 {
        let slot = device - self.device_id_base as i64;
        if (0..SLOT_COUNT as i64).contains(&slot) {
            slot
        } else {
            -1
        }
    }

    /// Device ids of the connected controllers.
    #[func]
    fn get_connected_devices(&self) -> PackedInt32Array {
        (0..SLOT_COUNT)
            .filter(|&i| self.slots[i].state.is_some())
            .map(|i| self.device_id_base + i as i32)
            .collect()
    }

    /// Like `Input.start_joy_vibration`, which can't reach this receiver.
    /// Magnitudes 0..1; `duration` in seconds, 0 = until `stop_vibration`.
    #[func]
    fn start_vibration(
        &mut self,
        slot: i64,
        weak_magnitude: f32,
        strong_magnitude: f32,
        duration: f64,
    ) {
        let Some(i) = self.slot_index(slot) else {
            return;
        };
        if self.receiver.is_none() {
            return;
        }
        let to_u8 = |m: f32| (m.clamp(0.0, 1.0) * 255.0).round() as u8;
        self.send(
            i,
            SlotCommand::Rumble {
                strong: to_u8(strong_magnitude),
                weak: to_u8(weak_magnitude),
            },
        );
        self.slots[i].vibration_left = Some(if duration > 0.0 { duration } else { -1.0 });
    }

    #[func]
    fn stop_vibration(&mut self, slot: i64) {
        let Some(i) = self.slot_index(slot) else {
            return;
        };
        self.send(i, SlotCommand::Rumble { strong: 0, weak: 0 });
        self.slots[i].vibration_left = None;
    }

    /// Sets the ring-of-light pattern (0–15, see the `Led` values in the README).
    #[func]
    fn set_led(&mut self, slot: i64, pattern: i64) {
        let Some(i) = self.slot_index(slot) else {
            return;
        };
        if let Some(led) = led_from_index(pattern) {
            self.send(i, SlotCommand::Led(led));
        }
    }

    /// Turns the controller off (holding Guide for 5 s does the same).
    #[func]
    fn power_off(&mut self, slot: i64) {
        if let Some(i) = self.slot_index(slot) {
            self.send(i, SlotCommand::PowerOff);
        }
    }

    /// Test hook: injects a pad state as if it came from the receiver.
    /// `buttons` uses the pad's bit layout (see README); sticks are raw i16, Y up-positive.
    #[func]
    #[allow(clippy::too_many_arguments)]
    fn simulate_state(
        &mut self,
        slot: i64,
        buttons: i64,
        left_trigger: i64,
        right_trigger: i64,
        left_x: i64,
        left_y: i64,
        right_x: i64,
        right_y: i64,
    ) {
        let Some(i) = self.slot_index(slot) else {
            return;
        };
        let c16 = |v: i64| v.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        let c8 = |v: i64| v.clamp(0, 255) as u8;
        let state = PadState {
            buttons: Buttons(buttons as u16),
            left_trigger: c8(left_trigger),
            right_trigger: c8(right_trigger),
            left_x: c16(left_x),
            left_y: c16(left_y),
            right_x: c16(right_x),
            right_y: c16(right_y),
        };
        self.handle(Event::State { slot: i, state });
    }

    /// Test hook: simulates a controller turning on or off.
    #[func]
    fn simulate_connection(&mut self, slot: i64, connected: bool) {
        let Some(i) = self.slot_index(slot) else {
            return;
        };
        self.handle(if connected {
            Event::ControllerConnected { slot: i }
        } else {
            Event::ControllerDisconnected { slot: i }
        });
    }
}

impl Xbox360Receiver {
    fn slot_index(&self, slot: i64) -> Option<usize> {
        usize::try_from(slot).ok().filter(|&i| i < SLOT_COUNT)
    }

    fn slot(&self, slot: i64) -> Option<&Slot> {
        self.slot_index(slot).map(|i| &self.slots[i])
    }

    fn send(&self, slot: usize, cmd: SlotCommand) {
        if let Some(rx) = &self.receiver {
            rx.send(slot, cmd);
        }
    }

    fn try_open(&mut self) {
        match Receiver::open() {
            Ok(rx) => {
                self.receiver = Some(rx);
                self.last_error = GString::new();
                self.signals().receiver_connected().emit();
            }
            Err(e) => {
                let msg = GString::from(&e.to_string());
                // Only log when the reason changes, not every retry.
                if msg != self.last_error {
                    godot_print!(
                        "Xbox360Receiver: {msg} (retrying every {}s)",
                        self.reconnect_interval
                    );
                    self.last_error = msg;
                }
            }
        }
    }

    fn close(&mut self) {
        for i in 0..SLOT_COUNT {
            if self.slots[i].state.is_some() {
                self.handle(Event::ControllerDisconnected { slot: i });
            }
        }
        if self.receiver.take().is_some() {
            self.signals().receiver_disconnected().emit();
        }
    }

    /// Handles pending events one at a time. Stops as soon as the receiver is gone
    /// (lost, or `stop()` called from a signal handler) so a late event can't
    /// resurrect a slot after `close()` reset it.
    fn drain_events(&mut self) {
        loop {
            let Some(event) = self.receiver.as_ref().and_then(Receiver::try_event) else {
                return;
            };
            self.handle(event);
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::ControllerConnected { slot } => {
                if self.slots[slot].state.is_none() {
                    self.apply(slot, Some(PadState::default()));
                    let device = self.get_device_id(slot as i64);
                    self.signals()
                        .controller_connected()
                        .emit(slot as i64, device);
                }
            }
            Event::ControllerDisconnected { slot } => {
                if self.slots[slot].state.is_some() {
                    self.apply(slot, None);
                    self.slots[slot].vibration_left = None;
                    let device = self.get_device_id(slot as i64);
                    self.signals()
                        .controller_disconnected()
                        .emit(slot as i64, device);
                }
            }
            Event::State { slot, state } => {
                if self.slots[slot].state.is_none() {
                    self.handle(Event::ControllerConnected { slot });
                }
                self.apply(slot, Some(state));
            }
            Event::ReceiverLost => {
                godot_warn!("Xbox360Receiver: receiver lost; will retry while started");
                self.last_error = "receiver lost (unplugged or claimed by another process)".into();
                self.close();
                self.retry_in = self.reconnect_interval;
            }
        }
    }

    /// Moves Godot's view of `slot` to `next`, emitting only what changed.
    fn apply(&mut self, slot: usize, next: Option<PadState>) {
        let changes = mapping::diff(self.slots[slot].state.as_ref(), next.as_ref());
        self.slots[slot].state = next;
        let device = self.device_id_base + slot as i32;
        let mut input = Input::singleton();
        for change in changes {
            match change {
                Change::Button { button, pressed } => {
                    let mut ev = InputEventJoypadButton::new_gd();
                    ev.set_device(device);
                    ev.set_button_index(button);
                    ev.set_pressed(pressed);
                    input.parse_input_event(&ev);
                }
                Change::Axis { axis, value } => {
                    let mut ev = InputEventJoypadMotion::new_gd();
                    ev.set_device(device);
                    ev.set_axis(axis);
                    ev.set_axis_value(value);
                    input.parse_input_event(&ev);
                }
            }
        }
    }

    fn tick_vibration(&mut self, delta: f64) {
        for i in 0..SLOT_COUNT {
            if let Some(left) = self.slots[i].vibration_left {
                if left < 0.0 {
                    continue; // until stopped
                }
                let left = left - delta;
                if left <= 0.0 {
                    self.send(i, SlotCommand::Rumble { strong: 0, weak: 0 });
                    self.slots[i].vibration_left = None;
                } else {
                    self.slots[i].vibration_left = Some(left);
                }
            }
        }
    }
}

fn led_from_index(i: i64) -> Option<Led> {
    use Led::*;
    const ALL: [Led; 16] = [
        Off,
        AllBlink,
        Player1Flash,
        Player2Flash,
        Player3Flash,
        Player4Flash,
        Player1,
        Player2,
        Player3,
        Player4,
        Rotate,
        Blink,
        SlowBlink,
        RotateTwo,
        PersistentSlowBlink,
        BlinkOnce,
    ];
    usize::try_from(i).ok().and_then(|i| ALL.get(i).copied())
}
