@tool
extends EditorPlugin

const AUTOLOAD_NAME := "X360Receiver"
const AUTOLOAD_PATH := "res://addons/x360_receiver/x360_receiver.tscn"


func _enable_plugin() -> void:
	add_autoload_singleton(AUTOLOAD_NAME, AUTOLOAD_PATH)


func _disable_plugin() -> void:
	remove_autoload_singleton(AUTOLOAD_NAME)
