extends "res://scripts/DealerIntelligence.gd"

func _ryorin_mod() -> Node:
	var m := get_node_or_null("/root/ModLoader/Ryorin-HardcoreMod")
	if m != null:
		return m
	return get_tree().get_first_node_in_group("ryorin_hardcore_mod")

func _ryorin_scan_table_items() -> Dictionary:
	inv_playerside = []
	inv_dealerside = []
	itemManager.itemArray_dealer = []
	itemManager.itemArray_instances_dealer = []

	var public_player_items: Array[String] = []
	var has_adrenaline := false
	var ch := itemManager.itemSpawnParent.get_children()

	for c in ch.size():
		if ch[c].get_child_count() > 1 and ch[c].get_child(0) is PickupIndicator:
			var temp_interaction: InteractionBranch = ch[c].get_child(1)
			if temp_interaction.itemName == "adrenaline" and not temp_interaction.isPlayerSide:
				has_adrenaline = true
				adrenalineSetup = true

	for c in ch.size():
		if ch[c].get_child_count() > 1 and ch[c].get_child(0) is PickupIndicator:
			var temp_indicator: PickupIndicator = ch[c].get_child(0)
			var temp_interaction: InteractionBranch = ch[c].get_child(1)
			if ch[c].transform.origin.z > 0:
				temp_indicator.whichSide = "right"
			else:
				temp_indicator.whichSide = "left"
			if not temp_interaction.isPlayerSide:
				inv_dealerside.append(temp_interaction.itemName)
				itemManager.itemArray_dealer.append(temp_interaction.itemName)
				itemManager.itemArray_instances_dealer.append(ch[c])

	for c in ch.size():
		if ch[c].get_child_count() > 1 and ch[c].get_child(0) is PickupIndicator:
			var temp_indicator: PickupIndicator = ch[c].get_child(0)
			var temp_interaction: InteractionBranch = ch[c].get_child(1)
			if ch[c].transform.origin.z > 0:
				temp_indicator.whichSide = "right"
			else:
				temp_indicator.whichSide = "left"
			if temp_interaction.isPlayerSide:
				public_player_items.append(temp_interaction.itemName)
				if has_adrenaline:
					itemManager.itemArray_dealer.append(temp_interaction.itemName)
					itemManager.itemArray_instances_dealer.append(ch[c])
					inv_playerside.append(temp_interaction.itemName)

	return {
		"has_adrenaline": has_adrenaline,
		"dealer_items": inv_dealerside.duplicate(),
		"player_items": public_player_items,
	}

func DealerChoice():
	# Fix vanilla 1-HP medicine death softlock: if Dealer dropped to 0 HP, trigger round win cleanly.
	if roundManager.health_opponent <= 0:
		roundManager.OutOfHealth("dealer")
		return

	var mod := _ryorin_mod()
	if not roundManager.endless or mod == null or not mod.is_hardcore_enabled() or not mod.solver_ready:
		await super.DealerChoice()
		return

	if roundManager.requestedWireCut:
		await roundManager.defibCutter.CutWire(roundManager.wireToCut)
	if shellSpawner.sequenceArray.size() == 0:
		if roundManager.barrelSawedOff:
			await get_tree().create_timer(0.6, false).timeout
			await roundManager.segmentManager.GrowBarrel()
		roundManager.StartRound(true)
		return

	mod.ensure_belief_synced(shellSpawner.sequenceArray, sequenceArray_knownShell)

	var scan := _ryorin_scan_table_items()
	var dealer_items_list: Array = scan["dealer_items"]
	var player_items_list: Array = scan["player_items"]
	var has_adrenaline: bool = bool(scan["has_adrenaline"])

	var max_hp := 4
	if roundManager.roundArray.size() > 0 and roundManager.roundArray[0] != null:
		max_hp = int(roundManager.roundArray[0].startingHealth)

	var d_cuff := 0
	if roundManager.dealerCuffed:
		d_cuff = 2 if dealerAboutToBreakFree else 1
	var p_cuff := 0
	if roundManager.playerCuffed:
		p_cuff = 2 if roundManager.playerAboutToBreakFree else 1

	var known_copy: Array[int] = []
	for v in mod.fair_known:
		known_copy.append(int(v))

	var req := {
		"max_hp": max_hp,
		"dealer_hp": int(roundManager.health_opponent),
		"player_hp": int(roundManager.health_player),
		"live": int(mod.fair_orig_live),
		"blank": int(mod.fair_orig_blank),
		"known": known_copy,
		"is_inverted": bool(mod.fair_slot0_inverted),
		"is_sawed": bool(roundManager.barrelSawedOff),
		"dealer_cuff": d_cuff,
		"player_cuff": p_cuff,
		"dealer_goes_first": bool(mod.is_dealer_first_enabled()),
		"dealer_item_names": dealer_items_list,
		"player_item_names": player_items_list,
		"time_budget_ms": int(mod.DEFAULT_TIME_BUDGET_MS),
	}

	var resp: Dictionary = await mod.solve_async(req)
	if not is_inside_tree() or shellSpawner.sequenceArray.size() == 0:
		return

	if not bool(resp.get("ok", false)):
		await super.DealerChoice()
		return

	var act = resp.get("action", null)
	if typeof(act) != TYPE_DICTIONARY:
		await super.DealerChoice()
		return

	var act_type: String = str(act.get("type", ""))

	# ------------------------------------------------------------------
	# Branch A: Shoot ("player" or "self")
	# ------------------------------------------------------------------
	if act_type == "shoot":
		var target: String = str(act.get("target", "player"))
		if target != "player" and target != "self":
			target = "player"
		mainLoopFinished = true
		if roundManager.waitingForDealerReturn:
			await get_tree().create_timer(1.8, false).timeout
			roundManager.waitingForDealerReturn = false
		if not dealerHoldingShotgun:
			GrabShotgun()
			await get_tree().create_timer(0.9, false).timeout
		await get_tree().create_timer(1.0, false).timeout
		Shoot(target)
		dealerTarget = ""
		knownShell = ""
		dealerKnowsShell = false
		return

	# ------------------------------------------------------------------
	# Branch B: Use own item or steal opponent item with Adrenaline
	# ------------------------------------------------------------------
	if act_type != "item" and act_type != "adrenaline":
		await super.DealerChoice()
		return

	var is_steal := (act_type == "adrenaline")
	var item_name: String = str(act.get("steal", "") if is_steal else act.get("item", ""))

	if is_steal:
		if not has_adrenaline or not player_items_list.has(item_name):
			await super.DealerChoice()
			return
	else:
		if not dealer_items_list.has(item_name):
			await super.DealerChoice()
			return

	# Put down shotgun if currently holding it
	if dealerHoldingShotgun:
		animator_shotgun.play("enemy put down shotgun")
		shellLoader.DealerHandsDropShotgun()
		dealerHoldingShotgun = false
		await get_tree().create_timer(0.45, false).timeout

	dealerUsedItem = true
	if roundManager.waitingForDealerReturn:
		await get_tree().create_timer(1.8, false).timeout
		roundManager.waitingForDealerReturn = false

	var returning := false

	# Apply item logical side effects matching vanilla + Hardcore upgrades
	match item_name:
		"magnifying glass":
			var actual_live: bool = (shellSpawner.sequenceArray[0] == "live")
			knownShell = "live" if actual_live else "blank"
			dealerTarget = "player" if actual_live else "self"
			dealerKnowsShell = true
			if sequenceArray_knownShell.size() > 0:
				sequenceArray_knownShell[0] = true
			mod.on_dealer_mag_reveal(actual_live)
		"cigarettes":
			pass # HealthCounter animation handles +1 HP clamped to maxHealth
		"expired medicine":
			var medicine_outcome := randf_range(0.0, 1.0)
			medicine.dealerDying = (medicine_outcome >= 0.5)
			usingMedicine = true
			returning = true
		"beer":
			shellEject_dealer.FadeOutShell()
			dealerKnowsShell = false
			knownShell = ""
		"handcuffs":
			roundManager.playerCuffed = true
			roundManager.playerAboutToBreakFree = false
		"handsaw":
			usingHandsaw = true
			roundManager.barrelSawedOff = true
			roundManager.currentShotgunDamage = 2
		"burner phone":
			var seq_len := shellSpawner.sequenceArray.size()
			if seq_len >= 2:
				var max_idx := mini(seq_len - 1, 7)
				var randindex := randi_range(1, max_idx)
				if randindex < sequenceArray_knownShell.size():
					sequenceArray_knownShell[randindex] = true
				mod.on_dealer_phone_reveal(randindex, shellSpawner.sequenceArray[randindex] == "live")
		"inverter":
			# Bidirectional flip: supports blank->live, live->blank, and blind invert!
			if shellSpawner.sequenceArray[0] == "live":
				shellSpawner.sequenceArray[0] = "blank"
			else:
				shellSpawner.sequenceArray[0] = "live"
			mod.on_inverter_used()
			if mod.fair_known.size() > 0 and mod.fair_known[0] != 0:
				dealerKnowsShell = true
				knownShell = "live" if mod.fair_known[0] == 1 else "blank"
				dealerTarget = "player" if mod.fair_known[0] == 1 else "self"
			else:
				dealerKnowsShell = false
				knownShell = ""
				dealerTarget = ""

	# Update AmountResource counts cleanly (without vanilla's steal double-count bug)
	var dealer_consumed := "adrenaline" if is_steal else item_name
	var amount_arr: Array[AmountResource] = amounts.array_amounts
	for res in amount_arr:
		if res.itemName == dealer_consumed:
			res.amount_dealer -= 1
			break

	# Execute native 3D hand grab & use animations
	if is_steal:
		hands.ryorin_force_own_side = true
		await hands.PickupItemFromTable("adrenaline")
		itemManager.numberOfItemsGrabbed_enemy -= 1
		adrenalineSetup = false
		itemManager.itemArray_dealer.erase("adrenaline")

		hands.stealing = true
		hands.ryorin_force_player_side = true
		await hands.PickupItemFromTable(item_name)
		itemManager.itemArray_dealer.erase(item_name)
	else:
		hands.ryorin_force_own_side = true
		await hands.PickupItemFromTable(item_name)
		itemManager.itemArray_dealer.erase(item_name)
		itemManager.numberOfItemsGrabbed_enemy -= 1

	if item_name == "cigarettes":
		await get_tree().create_timer(1.1, false).timeout

	if returning:
		return

	DealerChoice()
