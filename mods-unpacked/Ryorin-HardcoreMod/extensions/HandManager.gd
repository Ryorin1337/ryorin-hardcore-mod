extends "res://scripts/HandManager.gd"

var ryorin_force_player_side: bool = false
var ryorin_force_own_side: bool = false

func PickupItemFromTable(itemName : String):
	var forced := ryorin_force_player_side or ryorin_force_own_side
	var want_player_side := ryorin_force_player_side
	ryorin_force_player_side = false
	ryorin_force_own_side = false

	if forced:
		var list := itemManager.itemArray_instances_dealer
		var target_idx := -1
		for i in range(list.size()):
			var inst = list[i]
			if inst != null and inst.get_child_count() > 1:
				var inter = inst.get_child(1)
				if inter.itemName == itemName and bool(inter.isPlayerSide) == want_player_side:
					target_idx = i
					break
		if target_idx > 0:
			var chosen = list[target_idx]
			list.remove_at(target_idx)
			list.insert(0, chosen)

		# Fix vanilla HandManager.gd break-indentation bug where amounts.amount_player
		# only decremented when itemName happened to be amounts.array_amounts[0].
		if want_player_side and stealing and amounts != null:
			var arr: Array[AmountResource] = amounts.array_amounts
			if arr.size() > 0 and arr[0].itemName != itemName:
				for res in arr:
					if res.itemName == itemName:
						res.amount_player -= 1
						break

	await super.PickupItemFromTable(itemName)
