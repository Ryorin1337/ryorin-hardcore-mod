extends "res://scripts/ShellEjectManager.gd"

func _ryorin_mod() -> Node:
	var m := get_node_or_null("/root/ModLoader/Ryorin-HardcoreMod")
	if m != null:
		return m
	return get_tree().get_first_node_in_group("ryorin_hardcore_mod")

func _ryorin_notify_eject(was_live: bool) -> void:
	var m := _ryorin_mod()
	if m and m.has_method("on_shell_ejected"):
		m.on_shell_ejected(was_live)

func EjectShell():
	var was_live: bool = (shellSpawner.sequenceArray.size() > 0 and shellSpawner.sequenceArray[0] == "live")
	super.EjectShell()
	_ryorin_notify_eject(was_live)

func BeerEjection_player():
	var was_live: bool = (shellSpawner.sequenceArray.size() > 0 and shellSpawner.sequenceArray[0] == "live")
	super.BeerEjection_player()
	_ryorin_notify_eject(was_live)

func BeerEjection_dealer():
	var was_live: bool = (shellSpawner.sequenceArray.size() > 0 and shellSpawner.sequenceArray[0] == "live")
	super.BeerEjection_dealer()
	_ryorin_notify_eject(was_live)

func DeathEjection():
	var was_live: bool = (shellSpawner.sequenceArray.size() > 0 and shellSpawner.sequenceArray[0] == "live")
	super.DeathEjection()
	_ryorin_notify_eject(was_live)
