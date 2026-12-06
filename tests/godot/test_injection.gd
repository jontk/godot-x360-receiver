extends SceneTree
## Verifies that pad states injected by Xbox360Receiver reach Godot's Input API.
## Run: godot --headless --path tests/godot -s res://test_injection.gd

const A := 1 << 12
const LB := 1 << 8
const DPAD_UP := 1 << 0

var _failures := 0
var _connected: Array = []
var _disconnected: Array = []


func check(cond: bool, what: String) -> void:
	if cond:
		print("  ok   ", what)
	else:
		print("  FAIL ", what)
		_failures += 1


func near(a: float, b: float) -> bool:
	return absf(a - b) < 0.001


func _initialize() -> void:
	_run.call_deferred()


func _run() -> void:
	InputMap.add_action("jump")
	var jump := InputEventJoypadButton.new()
	jump.device = -1
	jump.button_index = JOY_BUTTON_A
	InputMap.action_add_event("jump", jump)

	var r: Node = ClassDB.instantiate("Xbox360Receiver")
	check(r != null, "Xbox360Receiver class is registered")
	if r == null:
		quit(1)
		return
	r.auto_start = false
	root.add_child(r)
	r.controller_connected.connect(func(s, d): _connected.append([s, d]))
	r.controller_disconnected.connect(func(s, d): _disconnected.append([s, d]))

	var dev: int = r.get_device_id(1)
	check(dev == 9, "slot 1 maps to device 9 by default")
	check(r.get_slot_for_device(9) == 1 and r.get_slot_for_device(0) == -1, "device -> slot lookup")
	check(r.get_device_id(4) == -1 and r.get_device_id(-1) == -1, "out-of-range slot has no device id")

	print("press A + LB + up, left stick up-right, left trigger full")
	r.simulate_state(1, A | LB | DPAD_UP, 255, 0, 32767, 32767, 0, -32768)
	await process_frame
	await process_frame
	check(_connected == [[1, 9]], "controller_connected(1, 9) emitted once")
	check(r.is_controller_connected(1), "slot 1 reported connected")
	check(r.get_connected_devices() == PackedInt32Array([9]), "connected devices")
	check(Input.is_joy_button_pressed(dev, JOY_BUTTON_A), "A pressed")
	check(Input.is_joy_button_pressed(dev, JOY_BUTTON_LEFT_SHOULDER), "LB pressed")
	check(Input.is_joy_button_pressed(dev, JOY_BUTTON_DPAD_UP), "dpad up pressed")
	check(not Input.is_joy_button_pressed(dev, JOY_BUTTON_B), "B not pressed")
	check(near(Input.get_joy_axis(dev, JOY_AXIS_LEFT_X), 1.0), "left x = 1")
	check(near(Input.get_joy_axis(dev, JOY_AXIS_LEFT_Y), -1.0), "left y = -1 (up is negative)")
	check(near(Input.get_joy_axis(dev, JOY_AXIS_RIGHT_Y), 1.0), "right y = 1 (down)")
	check(near(Input.get_joy_axis(dev, JOY_AXIS_TRIGGER_LEFT), 1.0), "left trigger = 1")
	check(Input.is_action_pressed("jump"), "InputMap action 'jump' (A, any device) pressed")

	print("pause: input keeps flowing")
	check(r.process_mode == Node.PROCESS_MODE_ALWAYS, "node processes while paused")

	print("move device_id_base while pressed")
	r.device_id_base = 20
	await process_frame
	await process_frame
	check(not Input.is_joy_button_pressed(dev, JOY_BUTTON_A), "old device id released")
	check(Input.is_joy_button_pressed(20 + 1, JOY_BUTTON_A), "new device id pressed")
	r.device_id_base = 8
	await process_frame
	await process_frame
	check(not Input.is_joy_button_pressed(21, JOY_BUTTON_A), "temporary id released")

	print("release A")
	r.simulate_state(1, LB, 255, 0, 32767, 32767, 0, -32768)
	await process_frame
	await process_frame
	check(not Input.is_joy_button_pressed(dev, JOY_BUTTON_A), "A released")
	check(not Input.is_action_pressed("jump"), "jump released")
	check(Input.is_joy_button_pressed(dev, JOY_BUTTON_LEFT_SHOULDER), "LB still pressed")

	print("disconnect")
	r.simulate_connection(1, false)
	await process_frame
	await process_frame
	check(_disconnected == [[1, 9]], "controller_disconnected(1, 9) emitted")
	check(not r.is_controller_connected(1), "slot 1 reported disconnected")
	check(not Input.is_joy_button_pressed(dev, JOY_BUTTON_LEFT_SHOULDER), "LB released on disconnect")
	check(near(Input.get_joy_axis(dev, JOY_AXIS_LEFT_X), 0.0), "left x reset on disconnect")
	check(near(Input.get_joy_axis(dev, JOY_AXIS_TRIGGER_LEFT), 0.0), "trigger reset on disconnect")

	print("out-of-range slots are ignored")
	r.simulate_state(7, A, 0, 0, 0, 0, 0, 0)
	r.simulate_state(-1, A, 0, 0, 0, 0, 0, 0)
	check(_connected.size() == 1, "no extra connections")

	r.queue_free()
	await process_frame
	await process_frame
	print("%s: %d failure(s)" % ["PASS" if _failures == 0 else "FAIL", _failures])
	quit(1 if _failures > 0 else 0)
