extends "res://scripts/ItemInteraction.gd"

func _ryorin_mod() -> Node:
	var m := get_node_or_null("/root/ModLoader/Ryorin-HardcoreMod")
	if m != null:
		return m
	return get_tree().get_first_node_in_group("ryorin_hardcore_mod")

func InteractWith(itemName : String):
	if itemName == "inverter":
		var m := _ryorin_mod()
		if m and m.has_method("on_inverter_used"):
			m.on_inverter_used()
	await super.InteractWith(itemName)
