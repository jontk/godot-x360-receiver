extends Control
## Live view of every receiver slot, read back through Godot's own Input API.
## Press A to rumble, B to cycle the LED pattern.

const BUTTONS := ["A", "B", "X", "Y", "BACK", "GUIDE", "START", "LS", "RS", "LB", "RB",
	"UP", "DOWN", "LEFT", "RIGHT"]

var _led := 0

@onready var _label: Label = $Label


func _ready() -> void:
	X360Receiver.controller_connected.connect(func(s, d): print("slot %d connected as device %d" % [s, d]))
	X360Receiver.controller_disconnected.connect(func(s, d): print("slot %d disconnected (device %d)" % [s, d]))


func _input(event: InputEvent) -> void:
	var slot: int = X360Receiver.get_slot_for_device(event.device)
	if slot < 0 or not event is InputEventJoypadButton:
		return
	if event.button_index == JOY_BUTTON_A:
		if event.pressed:
			X360Receiver.start_vibration(slot, 0.6, 0.6, 0.3)
	elif event.button_index == JOY_BUTTON_B and event.pressed:
		_led = (_led + 1) % 16
		X360Receiver.set_led(slot, _led)


func _process(_delta: float) -> void:
	var lines := PackedStringArray()
	lines.append("receiver: %s %s" % [
		"open" if X360Receiver.is_receiver_open() else "not open",
		X360Receiver.get_last_error()])
	lines.append("action jump: %s   move_right: %.2f" % [
		Input.is_action_pressed("jump"), Input.get_action_strength("move_right")])
	for slot in 4:
		var dev: int = X360Receiver.get_device_id(slot)
		if not X360Receiver.is_controller_connected(slot):
			lines.append("slot %d (device %d): -" % [slot, dev])
			continue
		var pressed := PackedStringArray()
		for i in BUTTONS.size():
			if Input.is_joy_button_pressed(dev, i):
				pressed.append(BUTTONS[i])
		lines.append("slot %d (device %d): L(%.2f, %.2f) R(%.2f, %.2f) LT %.2f RT %.2f  [%s]" % [
			slot, dev,
			Input.get_joy_axis(dev, JOY_AXIS_LEFT_X), Input.get_joy_axis(dev, JOY_AXIS_LEFT_Y),
			Input.get_joy_axis(dev, JOY_AXIS_RIGHT_X), Input.get_joy_axis(dev, JOY_AXIS_RIGHT_Y),
			Input.get_joy_axis(dev, JOY_AXIS_TRIGGER_LEFT), Input.get_joy_axis(dev, JOY_AXIS_TRIGGER_RIGHT),
			" ".join(pressed)])
	_label.text = "\n".join(lines)
