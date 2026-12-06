# godot-x360-receiver

Use **Xbox 360 wireless controllers through the Microsoft USB receiver** (`045e:0719`) in
Godot 4.6+ on macOS. No kext, no DriverKit extension, no SIP changes.

macOS has no driver for the receiver, so the device stays unclaimed. This GDExtension
configures it, claims its four controller interfaces from user space (IOKit via
[`nusb`](https://crates.io/crates/nusb)) and injects each controller into Godot as a
joypad via `Input.parse_input_event`. InputMap actions, `Input.is_action_pressed`,
`Input.get_joy_axis`, `Input.is_joy_button_pressed` and `_input` handlers work unchanged.

## Layout

```
crates/
  x360w-protocol/  no_std, zero-dep wire protocol (parse packets, build commands)
  x360w-usb/       user-space USB transport: one thread per slot, event channel
                   examples/monitor.rs: hardware check without Godot
  x360w-godot/     GDExtension (godot-rust, api-4-6): Xbox360Receiver node
addons/x360_receiver/   drop-in addon: .gdextension, plugin, autoload scene, bin/
demo/                   4.6 demo project (live view of all slots)
tests/godot/            headless integration test (no hardware needed)
scripts/                build.sh, install.sh
```

`x360w-protocol` has no Godot or USB dependencies on purpose. It is the part
that carries over to a future system-wide DriverKit driver (see Roadmap).

## Install

1. Download `x360_receiver-vX.Y.Z.zip` from the
   [latest release](https://github.com/jontk/godot-x360-receiver/releases/latest).
2. Extract it in your Godot 4.6+ project root. That creates `addons/x360_receiver/`.
3. Commit the folder with your project. The prebuilt `bin/libx360w_godot.dylib` is a
   universal binary (Intel + Apple Silicon), so no Rust toolchain is needed.

Then go to **Project → Project Settings → Plugins** and enable *Xbox 360 Wireless Receiver*.
This adds the `X360Receiver` autoload. Controllers appear as joypad devices
**8–11** (slots 0–3). Change this with `device_id_base`.

Actions bound to "All Devices" work as-is. For per-player input, use
`X360Receiver.get_device_id(slot)` and `get_slot_for_device(device)`.

### API (`Xbox360Receiver` / `X360Receiver`)

| Member | |
|---|---|
| `auto_start: bool = true` | open in `_ready` (never in the editor) |
| `device_id_base: int = 8` | Godot device id of slot 0 |
| `reconnect_interval: float = 2.0` | seconds between open attempts while the receiver is missing |
| `start() -> bool` / `stop()` | claim / release the receiver |
| `is_receiver_open()`, `get_last_error()` | status |
| `is_controller_connected(slot)`, `get_connected_devices()` | connected pads |
| `get_device_id(slot)`, `get_slot_for_device(device)` | id mapping |
| `start_vibration(slot, weak, strong, duration)`, `stop_vibration(slot)` | rumble (0..1; duration 0 = until stopped) |
| `set_led(slot, pattern)` | ring of light, 0–15 (table below) |
| `power_off(slot)` | turn the pad off (holding Guide for 5 s also does this) |
| signals `controller_connected(slot, device)`, `controller_disconnected(slot, device)`, `receiver_connected()`, `receiver_disconnected()` | |
| `simulate_state(...)`, `simulate_connection(...)` | test hooks |

LED patterns: 0 off, 1 all blink, 2–5 player 1–4 flash then on, 6–9 player 1–4 on,
10 rotate, 11 blink, 12 slow blink, 13 rotate two, 14 persistent slow blink, 15 blink once.

### Limitations

- **`Input.get_connected_joypads()` and `Input.start_joy_vibration()` don't see these pads.**
  Godot's joypad registry can't be extended from an extension. Use `get_connected_devices()`
  and `start_vibration()` instead.
- Only one process can own the receiver. The editor never opens it. If two games
  run at once, the second one keeps retrying until the first exits.
- Injected input reaches `Input` on the next frame. That's Godot's normal buffered-input latency.
- The node runs with `PROCESS_MODE_ALWAYS` (unless you set another mode), so controllers keep
  working in pause menus.
- Headset interfaces are ignored. Battery level isn't decoded yet.
- macOS only (universal binary). Linux and Windows already have drivers. The Apple Silicon
  half is built and tested in CI, but hasn't been tested with a real receiver yet.

## Build from source

Requires Rust 1.94+ and Godot 4.6+.

```sh
scripts/build.sh              # release build for this Mac → addons/x360_receiver/bin/
scripts/build.sh debug
scripts/build.sh universal    # x86_64 + arm64 via lipo (what releases ship)
                              # needs: rustup target add x86_64-apple-darwin aarch64-apple-darwin
scripts/install.sh /path/to/project          # symlink the addon into a project (development)
scripts/install.sh /path/to/project --copy   # or copy it
```

`.cargo/config.toml` pins the linker to Apple's `/usr/bin/cc`, so a non-Apple `cc` on PATH
can't break linking.

## Releasing

Run the **Release** workflow from the Actions tab with a version such as `0.2.0`. It runs
the tests, builds the universal dylib, commits it to `addons/x360_receiver/bin/` with the
version bump, tags `v0.2.0` and publishes a release with the addon zip. CI runs fmt, clippy,
unit tests, the universal build and the headless Godot test on every push and PR.

## Test

```sh
cargo test                                   # protocol, slot state machine, Godot mapping
godot --headless --path tests/godot --import # first time only
godot --headless --path tests/godot -s res://test_injection.gd
X360W_TRACE=1 cargo run -p x360w-usb --example monitor -- 60   # hardware, raw packets
```

## Protocol

From Linux `drivers/input/joystick/xpad.c` (`XTYPE_XBOX360W`). It matches the descriptors
seen on this receiver: 8 interfaces of class `ff/5d`, with the even ones (protocol `0x81`)
being controller slots, each with an interrupt IN/OUT pair (`0x81/0x01`, `0x83/0x03`, …).
The odd ones (`0x82`) are headsets.

| Inbound | Meaning |
|---|---|
| `08 XX` | presence: `XX & 0x80` controller, `& 0x40` headset |
| `00 01 .. .. 00 13 b0 b1 lt rt lx(2) ly(2) rx(2) ry(2) ...` | pad state at offset 4 |

Button bits (`b0 | b1 << 8`): up, down, left, right, start, back, LS, RS, LB, RB, guide, –, A, B, X, Y.

| Outbound (12 bytes) | |
|---|---|
| `08 00 0f c0 00…` | presence inquiry |
| `00 00 08 40+n 00…` | LED pattern n |
| `00 01 0f c0 00 strong weak 00…` | rumble |
| `00 00 08 c0 00…` | power off |

## Roadmap: system-wide driver (DriverKit)

To make the receiver work in every app (Steam, SDL, browsers), the same protocol
needs to live in a DriverKit extension that publishes each slot as a HID gamepad
(`IOUserHIDDevice`). DriverKit is a C++/IIG SDK. A Rust core could be linked in as a
`no_std` static library behind a thin C++ shell, which is why `x360w-protocol`
is `no_std` and dependency-free. Distribution needs Apple-granted DriverKit
USB/HID entitlements, which are tied to a vendor ID. Without them, a dext only loads
with SIP disabled and `systemextensionsctl developer on`.

## License

MIT. See [LICENSE](LICENSE).
