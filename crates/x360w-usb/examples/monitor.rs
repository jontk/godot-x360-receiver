//! Prints receiver events. Useful for checking hardware without Godot.
//!
//! ```sh
//! cargo run -p x360w-usb --example monitor -- 60   # run for 60 s (default 30)
//! ```
//! Press A to rumble briefly, B to cycle the LED pattern.

use std::time::{Duration, Instant};

use x360w_usb::{
    protocol::{Buttons, Led},
    Event, Receiver, SlotCommand,
};

fn main() {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);
    let rx = match Receiver::open() {
        Ok(rx) => rx,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    println!(
        "receiver open, {} slots; listening for {secs}s",
        rx.slot_count()
    );
    let end = Instant::now() + Duration::from_secs(secs);
    let mut prev = [Buttons(0); 4];
    let mut led = 0u8;
    while Instant::now() < end {
        let Some(ev) = rx.wait_event(Duration::from_millis(100)) else {
            continue;
        };
        println!("{ev:?}");
        match ev {
            Event::State { slot, state } => {
                let pressed = |b| state.buttons.contains(b) && !prev[slot].contains(b);
                if pressed(Buttons::A) {
                    rx.send(
                        slot,
                        SlotCommand::Rumble {
                            strong: 160,
                            weak: 160,
                        },
                    );
                } else if !state.buttons.contains(Buttons::A) && prev[slot].contains(Buttons::A) {
                    rx.send(slot, SlotCommand::Rumble { strong: 0, weak: 0 });
                }
                if pressed(Buttons::B) {
                    led = (led + 1) % 16;
                    let pattern = [
                        Led::Off,
                        Led::AllBlink,
                        Led::Player1Flash,
                        Led::Player2Flash,
                        Led::Player3Flash,
                        Led::Player4Flash,
                        Led::Player1,
                        Led::Player2,
                        Led::Player3,
                        Led::Player4,
                        Led::Rotate,
                        Led::Blink,
                        Led::SlowBlink,
                        Led::RotateTwo,
                        Led::PersistentSlowBlink,
                        Led::BlinkOnce,
                    ][led as usize];
                    println!("  LED -> {pattern:?}");
                    rx.send(slot, SlotCommand::Led(pattern));
                }
                prev[slot] = state.buttons;
            }
            Event::ReceiverLost => break,
            _ => {}
        }
    }
}
