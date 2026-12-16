extends "res://scripts/IntroManager.gd"

func _ryorin_mod() -> Node:
	var m := get_node_or_null("/root/ModLoader/Ryorin-HardcoreMod")
	if m != null:
		return m
	return get_tree().get_first_node_in_group("ryorin_hardcore_mod")

func Interaction_PillBottle():
	await super.Interaction_PillBottle()
	var m := _ryorin_mod()
	if m and m.has_method("show_pill_checkbox"):
		m.show_pill_checkbox(true)

func SelectedPill(selected : bool):
	var m := _ryorin_mod()
	if m and m.has_method("show_pill_checkbox"):
		m.show_pill_checkbox(false)
	await super.SelectedPill(selected)

func _exit_tree() -> void:
	if is_inside_tree():
		var m := _ryorin_mod()
		if m and m.has_method("show_pill_checkbox"):
			m.show_pill_checkbox(false)
