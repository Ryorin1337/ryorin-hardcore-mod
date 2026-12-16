# Ryorin's Hardcore Mod

A **BRMLNeo** AI overhaul mod for **Buckshot Roulette (Steam v2.2.0.6, Endless Mode / Double or Nothing)** that replaces the vanilla script-order Dealer with a **zero-cheat, multi-threaded Rust Adversarial Expectiminimax solver**.

## Features

- **Endless Mode Only:** Leaves Story Mode and Multiplayer completely untouched.
- **In-Game Pill-Screen Toggles:** When interacting with the bathroom pill bottle (`Double or Nothing`), toggle `[X] RYORIN'S HARDCORE AI` (`H`) and optional `[ ] DEALER GOES FIRST` (`F`) before clicking `YES`. Both states are saved to `user://ryorin_hardcore.cfg`.
- **Optional Dealer-First Mode:** Gives the Dealer the opening turn on every magazine load (and informs the solver's reload evaluation so it plays even more aggressively around magazine resets).
- **Zero-Cheat Fair Information:** The Dealer never reads the hidden `sequenceArray` shell order — not even indirectly after a blind Inverter. It tracks only public shell counts, ejected shells, its own Magnifying Glass / Burner Phone reads, and logical deductions.
- **Adversarial Expectiminimax Engine (~40M nodes/s in Rust):**
  - Models the human player as an optimal adversary (`MIN` nodes) rather than a naive script, so the Dealer actively disarms your lethal combos (e.g., stealing your Magnifying Glass, Saw, Cuff, or Cigarettes).
  - Full bidirectional Inverter support (including `live -> blank` self-shot turn steals and blind inverts).
  - Fixed vanilla `HandManager` steal targeting (can deliberately steal your copy of an item even when the Dealer owns one too) and fixed 1-HP Expired Medicine death handling.
  - Non-blocking background execution via Godot's `WorkerThreadPool` (350ms default think budget, zero frame drops, zero console window flash, zero disk log spam).
  - Empirically calibrated reload evaluation via 8,000+ self-play Endless simulations (~85% Dealer win rate vs solver-level play when Dealer Goes First is enabled, compared to ~53% for the vanilla Dealer).

## Installation (Requires BRMLNeo)

1. Install **[BRMLNeo](https://github.com/MSLaFaver/BRMLNeo)** (`override.cfg`, `addons/`, `godot/` into `Buckshot Roulette_windows/`; when launching from Steam, also copy `addons/` and `godot/` into the parent `Buckshot Roulette/` folder because Steam's working directory is the parent folder).
2. Download `Ryorin-HardcoreMod-v0.1.0.zip`.
3. Either:
   - **Packed (Recommended):** Drop `Ryorin-HardcoreMod-v0.1.0.zip` directly into `<game_dir>/mods/`, **or**
   - **Unpacked:** Extract `mods-unpacked/Ryorin-HardcoreMod/` into `<game_dir>/mods-unpacked/`.
4. Launch the game, click the bathroom pill bottle, verify `[X] RYORIN'S HARDCORE AI` is checked (and optionally enable `[X] DEALER GOES FIRST`), then click `YES`.

## Building From Source

```powershell
cargo test --release -- --test-threads=1
cargo build --release
python package_mod.py
```

The packaged BRMLNeo archive is written to `dist/Ryorin-HardcoreMod-v0.1.0.zip`.

## License

Copyright (c) 2026 Ryorin. **All Rights Reserved** (Source-Available). See [LICENSE](LICENSE) for details.
