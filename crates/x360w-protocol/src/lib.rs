//! Wire protocol for the Xbox 360 Wireless Receiver (USB `045e:0719` and relatives).
//!
//! This crate has no dependencies and is `no_std`, so the same code can back the
//! user-space transport used by the Godot extension today and a future DriverKit
//! driver.
//!
//! The protocol follows the Linux `xpad` driver (`drivers/input/joystick/xpad.c`,
//! `XTYPE_XBOX360W` paths):
//!
//! * The receiver exposes 8 vendor interfaces (class `ff/5d`). Even interfaces
//!   (protocol `0x81`) are controller slots 0–3; odd ones (protocol `0x82`) are headsets.
//! * Each controller interface has one interrupt IN and one interrupt OUT endpoint.
//! * Inbound packets: byte 0 bit 3 flags a presence change (byte 1 bit 7 = controller,
//!   bit 6 = headset); byte 1 == `0x01` means bytes 4.. carry pad state.
//! * Outbound commands are 12-byte packets (presence inquiry, LED, rumble, power off).
#![no_std]

/// Microsoft's USB vendor ID.
pub const VENDOR_ID: u16 = 0x045e;

/// Product IDs handled as an Xbox 360 wireless receiver (from xpad's device table).
pub const RECEIVER_PRODUCT_IDS: [u16; 3] = [
    0x0719, // Xbox 360 Wireless Receiver (for Windows)
    0x0291, // Xbox 360 Wireless Receiver (XBOX)
    0x02a9, // Xbox 360 Wireless Receiver (unofficial)
];

/// Number of controller slots on one receiver.
pub const SLOT_COUNT: usize = 4;

/// USB interface class/subclass/protocol of a controller slot interface.
pub const SLOT_INTERFACE_CLASS: u8 = 0xff;
pub const SLOT_INTERFACE_SUBCLASS: u8 = 0x5d;
pub const SLOT_INTERFACE_PROTOCOL: u8 = 0x81;

/// Length of every outbound command packet.
pub const COMMAND_LEN: usize = 12;

/// How long the Guide button must be held before the host should power the pad off.
/// The 360 wireless pad cannot turn itself off without host assistance.
pub const POWEROFF_HOLD_SECS: u64 = 5;

/// Returns true if `vendor_id:product_id` is a supported receiver.
pub fn is_receiver(vendor_id: u16, product_id: u16) -> bool {
    vendor_id == VENDOR_ID && RECEIVER_PRODUCT_IDS.contains(&product_id)
}

/// Button bitmask in the order the pad reports it (`data[2]` low byte, `data[3]` high byte).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Buttons(pub u16);

impl Buttons {
    pub const DPAD_UP: u16 = 1 << 0;
    pub const DPAD_DOWN: u16 = 1 << 1;
    pub const DPAD_LEFT: u16 = 1 << 2;
    pub const DPAD_RIGHT: u16 = 1 << 3;
    pub const START: u16 = 1 << 4;
    pub const BACK: u16 = 1 << 5;
    pub const LEFT_STICK: u16 = 1 << 6;
    pub const RIGHT_STICK: u16 = 1 << 7;
    pub const LB: u16 = 1 << 8;
    pub const RB: u16 = 1 << 9;
    pub const GUIDE: u16 = 1 << 10;
    pub const A: u16 = 1 << 12;
    pub const B: u16 = 1 << 13;
    pub const X: u16 = 1 << 14;
    pub const Y: u16 = 1 << 15;

    /// Every defined button bit, for iteration.
    pub const ALL: [u16; 15] = [
        Self::DPAD_UP,
        Self::DPAD_DOWN,
        Self::DPAD_LEFT,
        Self::DPAD_RIGHT,
        Self::START,
        Self::BACK,
        Self::LEFT_STICK,
        Self::RIGHT_STICK,
        Self::LB,
        Self::RB,
        Self::GUIDE,
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
    ];

    pub fn contains(self, bit: u16) -> bool {
        self.0 & bit != 0
    }
}

/// One snapshot of a controller's inputs, in the pad's native units.
///
/// Stick Y axes are as the pad reports them: **up is positive**.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadState {
    pub buttons: Buttons,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_x: i16,
    pub left_y: i16,
    pub right_x: i16,
    pub right_y: i16,
}

/// Presence information carried by a status-change packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    pub controller: bool,
    pub headset: bool,
}

/// What an inbound packet contained. A packet may carry presence, state, both or neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Packet {
    pub presence: Option<Presence>,
    pub state: Option<PadState>,
}

/// Offset of the pad report inside a receiver packet.
const PAD_OFFSET: usize = 4;
/// Bytes of the pad report we read (type, length, buttons×2, triggers×2, sticks×8).
const PAD_LEN: usize = 14;

/// Parses one packet read from a slot's interrupt IN endpoint.
pub fn parse_packet(data: &[u8]) -> Packet {
    let mut out = Packet::default();
    if data.len() < 2 {
        return out;
    }

    if data[0] & 0x08 != 0 {
        out.presence = Some(Presence {
            controller: data[1] & 0x80 != 0,
            headset: data[1] & 0x40 != 0,
        });
    }

    if data[1] == 0x01 {
        if let Some(pad) = data.get(PAD_OFFSET..PAD_OFFSET + PAD_LEN) {
            out.state = parse_pad_report(pad);
        }
    }
    out
}

/// Parses the 360 pad report (the bytes after the 4-byte wireless header).
fn parse_pad_report(p: &[u8]) -> Option<PadState> {
    // Message type 0x00 is the input report.
    if p[0] != 0x00 {
        return None;
    }
    let i16_at = |i: usize| i16::from_le_bytes([p[i], p[i + 1]]);
    Some(PadState {
        buttons: Buttons(u16::from_le_bytes([p[2], p[3]])),
        left_trigger: p[4],
        right_trigger: p[5],
        left_x: i16_at(6),
        left_y: i16_at(8),
        right_x: i16_at(10),
        right_y: i16_at(12),
    })
}

/// LED patterns, values as documented above `xpad_send_led_command`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Led {
    Off = 0,
    AllBlink = 1,
    Player1Flash = 2,
    Player2Flash = 3,
    Player3Flash = 4,
    Player4Flash = 5,
    Player1 = 6,
    Player2 = 7,
    Player3 = 8,
    Player4 = 9,
    Rotate = 10,
    Blink = 11,
    SlowBlink = 12,
    RotateTwo = 13,
    PersistentSlowBlink = 14,
    BlinkOnce = 15,
}

impl Led {
    /// The "blink, then on" pattern for a slot; what xpad sends when a pad connects.
    pub fn for_slot(slot: usize) -> Led {
        match slot % SLOT_COUNT {
            0 => Led::Player1Flash,
            1 => Led::Player2Flash,
            2 => Led::Player3Flash,
            _ => Led::Player4Flash,
        }
    }
}

/// An outbound command packet.
pub type Command = [u8; COMMAND_LEN];

/// Asks the receiver to report whether a controller is present on this slot.
pub fn inquiry_command() -> Command {
    [0x08, 0x00, 0x0f, 0xc0, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// Sets the ring-of-light pattern.
pub fn led_command(led: Led) -> Command {
    [0x00, 0x00, 0x08, 0x40 + led as u8, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// Sets rumble motor speeds. `strong` is the left (low-frequency) motor, `weak` the right.
pub fn rumble_command(strong: u8, weak: u8) -> Command {
    [0x00, 0x01, 0x0f, 0xc0, 0x00, strong, weak, 0, 0, 0, 0, 0]
}

/// Turns the controller off.
pub fn power_off_command() -> Command {
    [0x00, 0x00, 0x08, 0xc0, 0, 0, 0, 0, 0, 0, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a 29-byte receiver packet carrying a pad report.
    fn state_packet(buttons: u16, lt: u8, rt: u8, sticks: [i16; 4]) -> [u8; 29] {
        let mut d = [0u8; 29];
        d[1] = 0x01;
        d[2] = 0x00;
        d[3] = 0xf0;
        d[4] = 0x00; // report type
        d[5] = 0x13; // report length
        d[6..8].copy_from_slice(&buttons.to_le_bytes());
        d[8] = lt;
        d[9] = rt;
        for (i, v) in sticks.iter().enumerate() {
            d[10 + i * 2..12 + i * 2].copy_from_slice(&v.to_le_bytes());
        }
        d
    }

    #[test]
    fn parse_packet_table() {
        struct Case {
            name: &'static str,
            data: &'static [u8],
            want: Packet,
        }
        let none = Packet::default();
        let cases = [
            Case {
                name: "empty",
                data: &[],
                want: none,
            },
            Case {
                name: "one byte",
                data: &[0x08],
                want: none,
            },
            Case {
                name: "no controller (observed on hardware)",
                data: &[0x08, 0x00],
                want: Packet {
                    presence: Some(Presence {
                        controller: false,
                        headset: false,
                    }),
                    state: None,
                },
            },
            Case {
                name: "controller connected",
                data: &[0x08, 0x80],
                want: Packet {
                    presence: Some(Presence {
                        controller: true,
                        headset: false,
                    }),
                    state: None,
                },
            },
            Case {
                name: "controller and headset connected",
                data: &[0x08, 0xc0],
                want: Packet {
                    presence: Some(Presence {
                        controller: true,
                        headset: true,
                    }),
                    state: None,
                },
            },
            Case {
                name: "state flag but truncated report",
                data: &[0x00, 0x01, 0x00, 0xf0, 0x00, 0x13, 0x00],
                want: none,
            },
            Case {
                name: "non-input report type is ignored",
                data: &[
                    0x00, 0x01, 0x00, 0xf0, 0x01, 0x13, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
                want: none,
            },
            Case {
                name: "unrelated status packet",
                data: &[0x00, 0x0f, 0x00, 0xf0],
                want: none,
            },
        ];
        for c in cases {
            assert_eq!(parse_packet(c.data), c.want, "case: {}", c.name);
        }
    }

    #[test]
    fn parse_state_fields() {
        let cases: [(&str, u16, u8, u8, [i16; 4]); 5] = [
            ("idle", 0, 0, 0, [0, 0, 0, 0]),
            ("A pressed", Buttons::A, 0, 0, [0, 0, 0, 0]),
            (
                "guide + dpad up + RB",
                Buttons::GUIDE | Buttons::DPAD_UP | Buttons::RB,
                0,
                0,
                [0; 4],
            ),
            ("triggers full", 0, 255, 255, [0; 4]),
            ("stick extremes", 0, 0, 0, [i16::MIN, i16::MAX, -1, 1]),
        ];
        for (name, buttons, lt, rt, sticks) in cases {
            let pkt = state_packet(buttons, lt, rt, sticks);
            let got = parse_packet(&pkt);
            assert_eq!(got.presence, None, "case: {name}");
            assert_eq!(
                got.state,
                Some(PadState {
                    buttons: Buttons(buttons),
                    left_trigger: lt,
                    right_trigger: rt,
                    left_x: sticks[0],
                    left_y: sticks[1],
                    right_x: sticks[2],
                    right_y: sticks[3],
                }),
                "case: {name}"
            );
        }
    }

    #[test]
    fn button_bits_match_xpad_layout() {
        // data[2] bits 0..7 then data[3] bits 0..7, per xpad360_process_packet.
        let cases = [
            ("dpad up", 0x01, 0x00, Buttons::DPAD_UP),
            ("dpad down", 0x02, 0x00, Buttons::DPAD_DOWN),
            ("dpad left", 0x04, 0x00, Buttons::DPAD_LEFT),
            ("dpad right", 0x08, 0x00, Buttons::DPAD_RIGHT),
            ("start", 0x10, 0x00, Buttons::START),
            ("back", 0x20, 0x00, Buttons::BACK),
            ("left stick", 0x40, 0x00, Buttons::LEFT_STICK),
            ("right stick", 0x80, 0x00, Buttons::RIGHT_STICK),
            ("lb", 0x00, 0x01, Buttons::LB),
            ("rb", 0x00, 0x02, Buttons::RB),
            ("guide", 0x00, 0x04, Buttons::GUIDE),
            ("a", 0x00, 0x10, Buttons::A),
            ("b", 0x00, 0x20, Buttons::B),
            ("x", 0x00, 0x40, Buttons::X),
            ("y", 0x00, 0x80, Buttons::Y),
        ];
        for (name, lo, hi, bit) in cases {
            let b = Buttons(u16::from_le_bytes([lo, hi]));
            assert!(b.contains(bit), "case: {name}");
            assert_eq!(b.0, bit, "case: {name} has extra bits");
        }
    }

    #[test]
    fn presence_and_state_in_one_packet() {
        let mut pkt = state_packet(Buttons::B, 0, 0, [0; 4]);
        pkt[0] = 0x08;
        let got = parse_packet(&pkt);
        assert_eq!(
            got.presence,
            Some(Presence {
                controller: false,
                headset: false
            })
        );
        assert_eq!(got.state.map(|s| s.buttons), Some(Buttons(Buttons::B)));
    }

    #[test]
    fn commands_match_xpad() {
        let cases: [(&str, Command, Command); 6] = [
            (
                "inquiry",
                inquiry_command(),
                [0x08, 0x00, 0x0f, 0xc0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
            (
                "led off",
                led_command(Led::Off),
                [0, 0, 0x08, 0x40, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
            (
                "led player 3 flash",
                led_command(Led::Player3Flash),
                [0, 0, 0x08, 0x44, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
            (
                "led blink once",
                led_command(Led::BlinkOnce),
                [0, 0, 0x08, 0x4f, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
            (
                "rumble",
                rumble_command(0xaa, 0x55),
                [0x00, 0x01, 0x0f, 0xc0, 0x00, 0xaa, 0x55, 0, 0, 0, 0, 0],
            ),
            (
                "power off",
                power_off_command(),
                [0x00, 0x00, 0x08, 0xc0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
        ];
        for (name, got, want) in cases {
            assert_eq!(got, want, "case: {name}");
        }
    }

    #[test]
    fn led_for_slot_matches_xpad_identify() {
        // xpad: led_set_brightness((pad_nr % 4) + 2)
        for slot in 0..8 {
            assert_eq!(
                Led::for_slot(slot) as u8,
                (slot % 4) as u8 + 2,
                "slot {slot}"
            );
        }
    }

    #[test]
    fn receiver_ids() {
        let cases = [
            (0x045e, 0x0719, true),
            (0x045e, 0x0291, true),
            (0x045e, 0x02a9, true),
            (0x045e, 0x028e, false), // wired 360 pad
            (0x1234, 0x0719, false),
        ];
        for (v, p, want) in cases {
            assert_eq!(is_receiver(v, p), want, "{v:04x}:{p:04x}");
        }
    }
}
