extends "res://scripts/ShellLoader.gd"

func _ryorin_mod() -> Node:
	var m := get_node_or_null("/root/ModLoader/Ryorin-HardcoreMod")
	if m != null:
		return m
	return get_tree().get_first_node_in_group("ryorin_hardcore_mod")

func LoadShells():
	var mod := _ryorin_mod()
	if not roundManager.endless or mod == null or not mod.is_dealer_first_enabled():
		await super.LoadShells()
		return

	# Exact vanilla shell-loading sequence, then hand turn directly to Dealer!
	camera.BeginLerp("enemy")
	if not roundManager.shellLoadingSpedUp:
		await get_tree().create_timer(0.8, false).timeout
	await DealerHandsGrabShotgun()
	await get_tree().create_timer(0.2, false).timeout
	animator_shotgun.play("grab shotgun_pointing enemy")
	await get_tree().create_timer(0.45, false).timeout

	var numberOfShells: int = roundManager.roundArray[roundManager.currentRound].amountBlank + roundManager.roundArray[roundManager.currentRound].amountLive
	for _i in range(numberOfShells):
		speaker_loadShell.play()
		animator_dealerHandRight.play("load single shell")
		if roundManager.shellLoadingSpedUp:
			await get_tree().create_timer(0.17, false).timeout
		else:
			await get_tree().create_timer(0.32, false).timeout
	animator_dealerHandRight.play("RESET")
	dealerAI.Speaker_HandCrack()
	if roundManager.shellLoadingSpedUp:
		await get_tree().create_timer(0.17, false).timeout
	else:
		await get_tree().create_timer(0.42, false).timeout

	# Rack shotgun and place on table cleanly before Dealer begins acting
	animator_shotgun.play("enemy rack shotgun start")
	await get_tree().create_timer(0.8, false).timeout
	animator_shotgun.play("enemy put down shotgun")
	DealerHandsDropShotgun()
	dealerAI.dealerHoldingShotgun = false
	roundManager.playerCurrentTurnItemArray = []
	roundManager.waitingForDealerReturn = false
	await get_tree().create_timer(0.5, false).timeout

	if is_inside_tree() and roundManager.shellSpawner.sequenceArray.size() > 0:
		dealerAI.BeginDealerTurn()
