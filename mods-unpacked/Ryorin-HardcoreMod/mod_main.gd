extends Node

const MOD_ID := "Ryorin-HardcoreMod"
const CONFIG_PATH := "user://ryorin_hardcore.cfg"
const EXTRACT_DIR := "user://ryorin_hardcore"
const SOLVER_BIN_NAME := "ryorin_hardcore_solver.exe"
const DEFAULT_TIME_BUDGET_MS := 350

var mod_dir_path: String = ""
var solver_exe_path: String = ""
var solver_ready: bool = false

# Persistent user settings (toggled on the Endless pill-bottle choice screen)
var hardcore_enabled: bool = true
var dealer_goes_first: bool = false

# Strictly zero-cheat Dealer belief state for the current magazine
var fair_orig_live: int = 0
var fair_orig_blank: int = 0
var fair_known: Array[int] = [] # 0 = unknown, 1 = live, 2 = blank (Dealer legal knowledge ONLY)
var fair_slot0_inverted: bool = false

# UI nodes (minimal native CanvasLayer controls for max compatibility)
var _pill_layer: CanvasLayer = null
var _pill_checkbox: Button = null
var _pill_first_checkbox: Button = null
var _pill_visible: bool = false

func _init() -> void:
	mod_dir_path = ModLoaderMod.get_unpacked_dir().path_join(MOD_ID) + "/"
	_install_script_extensions()

func _install_script_extensions() -> void:
	var ext_dir := mod_dir_path + "extensions/"
	const EXTENSIONS = [
		"DealerIntelligence",
		"HandManager",
		"IntroManager",
		"ItemInteraction",
		"ShellLoader",
		"ShellSpawner",
		"ShellEjectManager",
	]
	for ext in EXTENSIONS:
		ModLoaderMod.install_script_extension(ext_dir + ext + ".gd")

func _ready() -> void:
	if mod_dir_path == "":
		mod_dir_path = ModLoaderMod.get_unpacked_dir().path_join(MOD_ID) + "/"
	add_to_group("ryorin_hardcore_mod")
	_load_config()
	_extract_solver_binary()
	_build_pill_checkbox()

func _input(event: InputEvent) -> void:
	if _pill_visible and event is InputEventKey and event.pressed and not event.echo:
		if event.keycode == KEY_H:
			_toggle_hardcore()
		elif event.keycode == KEY_F:
			_toggle_dealer_first()

# ---------------------------------------------------------------------------
# Persistent config & Endless pill-screen checkboxes
# ---------------------------------------------------------------------------

func is_hardcore_enabled() -> bool:
	return hardcore_enabled

func is_dealer_first_enabled() -> bool:
	return dealer_goes_first

func _load_config() -> void:
	var cfg := ConfigFile.new()
	if cfg.load(CONFIG_PATH) == OK:
		hardcore_enabled = bool(cfg.get_value("general", "hardcore_enabled", true))
		dealer_goes_first = bool(cfg.get_value("general", "dealer_goes_first", false))
	else:
		hardcore_enabled = true
		dealer_goes_first = false

func _save_config() -> void:
	var cfg := ConfigFile.new()
	cfg.set_value("general", "hardcore_enabled", hardcore_enabled)
	cfg.set_value("general", "dealer_goes_first", dealer_goes_first)
	cfg.save(CONFIG_PATH)

func _toggle_hardcore() -> void:
	hardcore_enabled = not hardcore_enabled
	_save_config()
	_update_pill_checkbox_visual()

func _toggle_dealer_first() -> void:
	dealer_goes_first = not dealer_goes_first
	_save_config()
	_update_pill_checkbox_visual()

func show_pill_checkbox(show_ui: bool) -> void:
	_pill_visible = show_ui
	_update_pill_checkbox_visual()
	if _pill_checkbox:
		_pill_checkbox.visible = show_ui
	if _pill_first_checkbox:
		_pill_first_checkbox.visible = show_ui

func _make_pill_button(node_name: String, top_y: float, bottom_y: float, game_font) -> Button:
	var btn := Button.new()
	btn.name = node_name
	btn.visible = false
	btn.focus_mode = Control.FOCUS_NONE
	btn.mouse_filter = Control.MOUSE_FILTER_STOP
	btn.set_anchors_preset(Control.PRESET_CENTER_TOP)
	btn.anchor_left = 0.5
	btn.anchor_right = 0.5
	btn.anchor_top = 0.0
	btn.anchor_bottom = 0.0
	btn.offset_left = -220.0
	btn.offset_right = 220.0
	btn.offset_top = top_y
	btn.offset_bottom = bottom_y
	btn.add_theme_font_size_override("font_size", 19)
	if game_font:
		btn.add_theme_font_override("font", game_font)
	return btn

func _build_pill_checkbox() -> void:
	_pill_layer = CanvasLayer.new()
	_pill_layer.name = "RyorinPillCheckboxLayer"
	_pill_layer.layer = 100
	add_child(_pill_layer)

	var game_font = null
	if ResourceLoader.exists("res://fonts/fake receipt.otf"):
		game_font = load("res://fonts/fake receipt.otf")

	_pill_checkbox = _make_pill_button("RyorinHardcoreCheckbox", 20.0, 58.0, game_font)
	_pill_checkbox.pressed.connect(_toggle_hardcore)
	_pill_layer.add_child(_pill_checkbox)

	_pill_first_checkbox = _make_pill_button("RyorinDealerFirstCheckbox", 64.0, 102.0, game_font)
	_pill_first_checkbox.pressed.connect(_toggle_dealer_first)
	_pill_layer.add_child(_pill_first_checkbox)

	_update_pill_checkbox_visual()

func _style_toggle_btn(btn: Button, active: bool, label: String) -> void:
	if btn == null:
		return
	if active:
		btn.text = "[X] " + label
		btn.add_theme_color_override("font_color", Color(1.0, 0.28, 0.25, 1.0))
		btn.add_theme_color_override("font_hover_color", Color(1.0, 0.45, 0.40, 1.0))
	else:
		btn.text = "[ ] " + label
		btn.add_theme_color_override("font_color", Color(0.75, 0.75, 0.75, 1.0))
		btn.add_theme_color_override("font_hover_color", Color(1.0, 1.0, 1.0, 1.0))

func _update_pill_checkbox_visual() -> void:
	_style_toggle_btn(_pill_checkbox, hardcore_enabled, "RYORIN'S HARDCORE AI")
	_style_toggle_btn(_pill_first_checkbox, dealer_goes_first, "DEALER GOES FIRST")

# ---------------------------------------------------------------------------
# Solver binary extraction (works from BOTH BRMLNeo .zip and mods-unpacked/)
# ---------------------------------------------------------------------------

func _extract_solver_binary() -> void:
	if OS.get_name() != "Windows":
		solver_ready = false
		return

	var res_bin := mod_dir_path + "bin/" + SOLVER_BIN_NAME
	if not FileAccess.file_exists(res_bin):
		solver_ready = false
		return

	var src_bytes: PackedByteArray = FileAccess.get_file_as_bytes(res_bin)
	if src_bytes.is_empty():
		solver_ready = false
		return

	DirAccess.make_dir_recursive_absolute(ProjectSettings.globalize_path(EXTRACT_DIR))
	var dst_user := EXTRACT_DIR + "/" + SOLVER_BIN_NAME
	var need_write := true

	if FileAccess.file_exists(dst_user):
		var existing_bytes: PackedByteArray = FileAccess.get_file_as_bytes(dst_user)
		if existing_bytes == src_bytes:
			need_write = false

	if need_write:
		var wf := FileAccess.open(dst_user, FileAccess.WRITE)
		if wf == null:
			solver_ready = false
			return
		wf.store_buffer(src_bytes)
		wf.close()

	solver_exe_path = ProjectSettings.globalize_path(dst_user)
	var test_out: Array = []
	var rc: int = OS.execute(solver_exe_path, ["--version"], test_out, true)
	solver_ready = (rc == 0 and test_out.size() > 0)

# ---------------------------------------------------------------------------
# Fair zero-cheat Dealer belief tracker (NEVER peeks at hidden sequenceArray)
# ---------------------------------------------------------------------------

func on_magazine_loaded(num_live: int, num_blank: int) -> void:
	fair_orig_live = max(0, num_live)
	fair_orig_blank = max(0, num_blank)
	fair_known.clear()
	var total := fair_orig_live + fair_orig_blank
	for _i in range(total):
		fair_known.append(0)
	fair_slot0_inverted = false

func on_shell_ejected(actual_is_live: bool) -> void:
	var orig_was_live: bool = (not actual_is_live) if fair_slot0_inverted else actual_is_live
	if orig_was_live:
		fair_orig_live = max(0, fair_orig_live - 1)
	else:
		fair_orig_blank = max(0, fair_orig_blank - 1)
	if fair_known.size() > 0:
		fair_known.remove_at(0)
	fair_slot0_inverted = false

func on_inverter_used() -> void:
	if fair_known.size() > 0 and fair_known[0] != 0:
		if fair_slot0_inverted:
			fair_slot0_inverted = false
		elif fair_known[0] == 1:
			fair_known[0] = 2
			fair_orig_live = max(0, fair_orig_live - 1)
			fair_orig_blank += 1
		else:
			fair_known[0] = 1
			fair_orig_blank = max(0, fair_orig_blank - 1)
			fair_orig_live += 1
	else:
		fair_slot0_inverted = not fair_slot0_inverted

func on_dealer_mag_reveal(actual_is_live: bool) -> void:
	if fair_slot0_inverted:
		fair_slot0_inverted = false
		if actual_is_live:
			fair_orig_blank = max(0, fair_orig_blank - 1)
			fair_orig_live += 1
		else:
			fair_orig_live = max(0, fair_orig_live - 1)
			fair_orig_blank += 1
	if fair_known.size() > 0:
		fair_known[0] = 1 if actual_is_live else 2

func on_dealer_phone_reveal(slot_index: int, is_live: bool) -> void:
	if slot_index >= 0 and slot_index < fair_known.size():
		fair_known[slot_index] = 1 if is_live else 2

func ensure_belief_synced(sequence_array: Array, dealer_known_flags: Array) -> void:
	var n: int = sequence_array.size()
	var counts_ok := (fair_orig_live + fair_orig_blank == n and fair_known.size() == n)
	if counts_ok and not fair_slot0_inverted:
		# Public shell totals must match whenever slot 0 is not blind-inverted (zero leak of order!)
		if fair_orig_live != sequence_array.count("live") or fair_orig_blank != sequence_array.count("blank"):
			counts_ok = false

	if counts_ok:
		# Also honor any slot Dealer already legally observed via vanilla flags
		for i in range(min(n, dealer_known_flags.size())):
			if dealer_known_flags[i] and fair_known[i] == 0:
				var is_live_slot: bool = (sequence_array[i] == "live")
				if i == 0 and fair_slot0_inverted:
					on_dealer_mag_reveal(is_live_slot)
				else:
					fair_known[i] = 1 if is_live_slot else 2
		return

	# Safety resync if an animation skipped/reordered an ejection hook
	fair_orig_live = sequence_array.count("live")
	fair_orig_blank = sequence_array.count("blank")
	fair_slot0_inverted = false
	fair_known.clear()
	for i in range(n):
		if i < dealer_known_flags.size() and dealer_known_flags[i]:
			fair_known.append(1 if sequence_array[i] == "live" else 2)
		else:
			fair_known.append(0)

# ---------------------------------------------------------------------------
# Async non-blocking solver invocation via WorkerThreadPool
# ---------------------------------------------------------------------------

func solve_async(req: Dictionary) -> Dictionary:
	if not solver_ready:
		return {"ok": false}

	var json_str: String = JSON.stringify(req)
	var b64: String = Marshalls.utf8_to_base64(json_str)
	var exe_path: String = solver_exe_path

	var box: Dictionary = {"rc": -1, "out": []}
	var task_id: int = WorkerThreadPool.add_task(func() -> void:
		var out_arr: Array = []
		var code: int = OS.execute(exe_path, ["--b64", b64], out_arr, true)
		box["rc"] = code
		box["out"] = out_arr
	)

	while not WorkerThreadPool.is_task_completed(task_id):
		await get_tree().process_frame
	WorkerThreadPool.wait_for_task_completion(task_id)

	var rc: int = int(box["rc"])
	var out_arr: Array = box["out"]
	if rc != 0 or out_arr.is_empty():
		return {"ok": false}

	var raw_line: String = str(out_arr[0]).strip_edges()
	var nl_idx: int = raw_line.find("\n")
	if nl_idx != -1:
		raw_line = raw_line.substr(0, nl_idx).strip_edges()

	var parsed = JSON.parse_string(raw_line)
	if typeof(parsed) != TYPE_DICTIONARY:
		return {"ok": false}

	return parsed
