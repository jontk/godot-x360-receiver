//! Pure mapping from pad state to Godot joypad buttons/axes. No engine calls,
//! so it is unit-testable without a running Godot.

use godot::global::{JoyAxis, JoyButton};
use x360w_protocol::{Buttons, PadState};

/// Pad button bit → Godot's SDL-style joypad button.
pub const BUTTON_MAP: [(u16, JoyButton); 15] = [
    (Buttons::A, JoyButton::A),
    (Buttons::B, JoyButton::B),
    (Buttons::X, JoyButton::X),
    (Buttons::Y, JoyButton::Y),
    (Buttons::BACK, JoyButton::BACK),
    (Buttons::GUIDE, JoyButton::GUIDE),
    (Buttons::START, JoyButton::START),
    (Buttons::LEFT_STICK, JoyButton::LEFT_STICK),
    (Buttons::RIGHT_STICK, JoyButton::RIGHT_STICK),
    (Buttons::LB, JoyButton::LEFT_SHOULDER),
    (Buttons::RB, JoyButton::RIGHT_SHOULDER),
    (Buttons::DPAD_UP, JoyButton::DPAD_UP),
    (Buttons::DPAD_DOWN, JoyButton::DPAD_DOWN),
    (Buttons::DPAD_LEFT, JoyButton::DPAD_LEFT),
    (Buttons::DPAD_RIGHT, JoyButton::DPAD_RIGHT),
];

/// Godot axes in the order [`axis_values`] returns them.
pub const AXES: [JoyAxis; 6] = [
    JoyAxis::LEFT_X,
    JoyAxis::LEFT_Y,
    JoyAxis::RIGHT_X,
    JoyAxis::RIGHT_Y,
    JoyAxis::TRIGGER_LEFT,
    JoyAxis::TRIGGER_RIGHT,
];

fn stick(v: i16) -> f32 {
    (v as f32 / 32767.0).clamp(-1.0, 1.0)
}

/// Godot's stick Y convention is down-positive; the pad reports up-positive.
fn stick_y(v: i16) -> f32 {
    (-(v as i32) as f32 / 32767.0).clamp(-1.0, 1.0)
}

fn trigger(v: u8) -> f32 {
    v as f32 / 255.0
}

/// Axis values in Godot units, ordered as [`AXES`]. Sticks −1..1, triggers 0..1.
pub fn axis_values(s: &PadState) -> [f32; 6] {
    [
        stick(s.left_x),
        stick_y(s.left_y),
        stick(s.right_x),
        stick_y(s.right_y),
        trigger(s.left_trigger),
        trigger(s.right_trigger),
    ]
}

/// A change to report to Godot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Button { button: JoyButton, pressed: bool },
    Axis { axis: JoyAxis, value: f32 },
}

/// Changes needed to move Godot from `prev` to `next`. `None` means "neutral":
/// nothing pressed and all axes zero, which is what a disconnected pad looks like.
pub fn diff(prev: Option<&PadState>, next: Option<&PadState>) -> Vec<Change> {
    let neutral = PadState::default();
    let (p, n) = (prev.unwrap_or(&neutral), next.unwrap_or(&neutral));
    let mut out = Vec::new();
    for (bit, button) in BUTTON_MAP {
        let (was, is) = (p.buttons.contains(bit), n.buttons.contains(bit));
        if was != is {
            out.push(Change::Button {
                button,
                pressed: is,
            });
        }
    }
    let (pa, na) = (axis_values(p), axis_values(n));
    // On (re)connect, report every axis once so Godot's stored values are fresh.
    let force_axes = prev.is_none() && next.is_some();
    for i in 0..AXES.len() {
        if force_axes || pa[i] != na[i] {
            out.push(Change::Axis {
                axis: AXES[i],
                value: na[i],
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use godot::obj::EngineEnum;

    fn pad(buttons: u16, lt: u8, rt: u8, sticks: [i16; 4]) -> PadState {
        PadState {
            buttons: Buttons(buttons),
            left_trigger: lt,
            right_trigger: rt,
            left_x: sticks[0],
            left_y: sticks[1],
            right_x: sticks[2],
            right_y: sticks[3],
        }
    }

    #[test]
    fn axis_conversion_table() {
        let cases = [
            (
                "neutral",
                pad(0, 0, 0, [0; 4]),
                [0.0, -0.0, 0.0, -0.0, 0.0, 0.0],
            ),
            (
                "full right / up",
                pad(0, 0, 0, [32767, 32767, 32767, 32767]),
                [1.0, -1.0, 1.0, -1.0, 0.0, 0.0],
            ),
            (
                "full left / down",
                pad(0, 0, 0, [-32768, -32768, -32768, -32768]),
                [-1.0, 1.0, -1.0, 1.0, 0.0, 0.0],
            ),
            (
                "triggers",
                pad(0, 255, 0, [0; 4]),
                [0.0, -0.0, 0.0, -0.0, 1.0, 0.0],
            ),
        ];
        for (name, s, want) in cases {
            let got = axis_values(&s);
            for i in 0..6 {
                assert!(
                    (got[i] - want[i]).abs() < 1e-6,
                    "case {name} axis {i}: {} vs {}",
                    got[i],
                    want[i]
                );
            }
        }
    }

    #[test]
    fn button_map_covers_every_pad_button_once() {
        for bit in Buttons::ALL {
            assert_eq!(
                BUTTON_MAP.iter().filter(|(b, _)| *b == bit).count(),
                1,
                "bit {bit:#06x}"
            );
        }
        let mut seen: Vec<i32> = BUTTON_MAP.iter().map(|(_, j)| j.ord()).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(
            seen.len(),
            BUTTON_MAP.len(),
            "Godot buttons must be distinct"
        );
    }

    #[test]
    fn diff_table() {
        let idle = pad(0, 0, 0, [0; 4]);
        let a = pad(Buttons::A, 0, 0, [0; 4]);
        let a_lt = pad(Buttons::A, 255, 0, [0; 4]);
        type Case = (
            &'static str,
            Option<PadState>,
            Option<PadState>,
            Vec<Change>,
        );
        let cases: Vec<Case> = vec![
            ("no change", Some(idle), Some(idle), vec![]),
            (
                "press",
                Some(idle),
                Some(a),
                vec![Change::Button {
                    button: JoyButton::A,
                    pressed: true,
                }],
            ),
            (
                "release",
                Some(a),
                Some(idle),
                vec![Change::Button {
                    button: JoyButton::A,
                    pressed: false,
                }],
            ),
            (
                "axis only",
                Some(a),
                Some(a_lt),
                vec![Change::Axis {
                    axis: JoyAxis::TRIGGER_LEFT,
                    value: 1.0,
                }],
            ),
            (
                "disconnect releases everything",
                Some(a_lt),
                None,
                vec![
                    Change::Button {
                        button: JoyButton::A,
                        pressed: false,
                    },
                    Change::Axis {
                        axis: JoyAxis::TRIGGER_LEFT,
                        value: 0.0,
                    },
                ],
            ),
            (
                "connect reports all axes",
                None,
                Some(idle),
                AXES.iter()
                    .zip(axis_values(&idle))
                    .map(|(&axis, value)| Change::Axis { axis, value })
                    .collect(),
            ),
        ];
        for (name, prev, next, want) in cases {
            assert_eq!(diff(prev.as_ref(), next.as_ref()), want, "case: {name}");
        }
    }
}
