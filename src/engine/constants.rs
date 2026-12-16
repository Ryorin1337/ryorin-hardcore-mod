use super::types::NUM_ITEMS;

/// Expired Medicine probabilities (matching Steam v2.2.0.6 MedicineManager.gd: 50% +2 HP / 50% -1 HP)
pub const MED_HEAL_PROB: f64 = 0.5;
pub const MED_HEAL_AMOUNT: u8 = 2;
pub const MED_DAMAGE_AMOUNT: u8 = 1;

/// Default node budget for deterministic unit tests and default wall-clock budget (ms) for live play
pub const DEFAULT_NODE_BUDGET: usize = 60_000;
pub const DEFAULT_THINK_TIME_MS: u64 = 350;

/// Symmetric reload/leaf heuristic weights (from Dealer's perspective: positive favors Dealer).
/// `item_values` order matches `ItemKey`: [Mag, Saw, Beer, Cuff, Cig, Inv, Adrenaline, Med, Phone].
#[derive(Clone, Copy, Debug)]
pub struct HeuristicConfig {
    pub hp_diff_weight: f64,
    pub one_hp_penalty: f64,
    pub reload_first_mover_base: f64,
    pub mid_round_turn_bonus: f64,
    pub full_hp_cig_factor: f64,
    pub one_hp_med_factor: f64,
    pub full_hp_med_factor: f64,
    pub sigmoid_k: f64,
    /// `0.0` = flat item values across `max_hp`; `1.0` = scale inversely with `max_hp` (`4.0 / max_hp`).
    pub item_hp_inv_scale: f64,
    pub item_values: [f64; NUM_ITEMS],
}

/// Empirically calibrated via 8,000-game Endless self-play logistic regression + 6,000-game paired ablation
/// (Brier 0.209 -> 0.113, +161 net wins over 6,000 paired seeds, z = +6.62).
pub const DEFAULT_HEURISTIC: HeuristicConfig = HeuristicConfig {
    hp_diff_weight: 2.20,
    one_hp_penalty: 0.25,
    reload_first_mover_base: 3.30,
    mid_round_turn_bonus: 0.22,
    full_hp_cig_factor: 0.55,
    one_hp_med_factor: 0.20,
    full_hp_med_factor: 0.35,
    sigmoid_k: 1.0,
    item_hp_inv_scale: 0.5,
    item_values: [
        0.30, // Mag
        0.38, // Saw
        0.16, // Beer
        0.40, // Cuff
        0.26, // Cig
        0.25, // Inv
        0.34, // Adrenaline
        0.12, // Med
        0.15, // Phone
    ],
};
