extends "res://scripts/ShellSpawner.gd"

func _ryorin_mod() -> Node:
	var m := get_node_or_null("/root/ModLoader/Ryorin-HardcoreMod")
	if m != null:
		return m
	return get_tree().get_first_node_in_group("ryorin_hardcore_mod")

func SpawnShells(numberOfShells : int, numberOfLives : int, numberOfBlanks : int, shufflingArray : bool):
	super.SpawnShells(numberOfShells, numberOfLives, numberOfBlanks, shufflingArray)
	var m := _ryorin_mod()
	if m and m.has_method("on_magazine_loaded"):
		m.on_magazine_loaded(numberOfLives, numberOfBlanks)
