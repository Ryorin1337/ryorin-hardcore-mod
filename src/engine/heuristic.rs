use super::constants::{HeuristicConfig, DEFAULT_HEURISTIC};
use super::probability::get_physical_slot0_live_prob;
use super::types::{GameState, ItemCounts, ItemKey, SlotKnowledge, TurnOwner, MAX_SHELLS};

#[inline]
fn evaluate_side_items(
    items: &ItemCounts,
    hp: u8,
    max_hp: u8,
    item_scale: f64,
    cfg: &HeuristicConfig,
) -> f64 {
    let mut total = 0.0;
    for key in ItemKey::ALL {
        let count = items.get(key);
        if count == 0 {
            continue;
        }
        let mut unit_val = cfg.item_values[key.index()] * item_scale;
        if key == ItemKey::Cig {
            if hp >= max_hp {
                unit_val *= cfg.full_hp_cig_factor;
            }
        } else if key == ItemKey::Med {
            if hp <= 1 {
                unit_val *= cfg.one_hp_med_factor;
            } else if hp >= max_hp {
                unit_val *= cfg.full_hp_med_factor;
            }
        }
        total += (count as f64) * unit_val;
    }
    total
}

#[inline]
pub fn evaluate_heuristic(state: &GameState) -> f64 {
    evaluate_heuristic_with(state, &DEFAULT_HEURISTIC)
}

/// Heuristic evaluation from Dealer's perspective (returns Dealer win probability in [0, 1]).
/// Strictly symmetric on HP, 1-HP danger, cuffs, saw, info, and items; reload favors first mover.
#[inline]
pub fn evaluate_heuristic_with(state: &GameState, cfg: &HeuristicConfig) -> f64 {
    if state.player_hp == 0 {
        return 1.0;
    }
    if state.dealer_hp == 0 {
        return 0.0;
    }

    let max_hp = state.max_hp.max(1);
    let item_scale = 1.0 + cfg.item_hp_inv_scale * (4.0 / (max_hp as f64) - 1.0);
    let hp_diff = (state.dealer_hp as f64 - state.player_hp as f64) / (max_hp as f64);
    let mut score = hp_diff * cfg.hp_diff_weight;

    // Symmetric 1-HP danger adjustment
    if state.dealer_hp == 1 {
        score -= cfg.one_hp_penalty;
    }
    if state.player_hp == 1 {
        score += cfg.one_hp_penalty;
    }

    let total = state.total_shells().min(MAX_SHELLS);
    if total == 0 {
        let first_mover_bonus = cfg.reload_first_mover_base / (max_hp as f64).sqrt();
        if state.dealer_goes_first {
            score += first_mover_bonus;
        } else {
            score -= first_mover_bonus;
        }
    } else {
        score += match state.turn {
            TurnOwner::Dealer => cfg.mid_round_turn_bonus,
            TurnOwner::Player => -cfg.mid_round_turn_bonus,
        };

        let cuff_val = cfg.item_values[ItemKey::Cuff.index()] * item_scale;
        if state.player_cuff == 1 {
            score += cuff_val * 0.95;
        }
        if state.dealer_cuff == 1 {
            score -= cuff_val * 0.95;
        }

        if state.is_sawed {
            let p_live = get_physical_slot0_live_prob(state);
            let saw_val = cfg.item_values[ItemKey::Saw.index()] * item_scale;
            let saw_bonus = if state.is_inverted {
                saw_val * 0.45 * p_live
            } else {
                saw_val * 0.85 * p_live
            };
            score += match state.turn {
                TurnOwner::Dealer => saw_bonus,
                TurnOwner::Player => -saw_bonus,
            };
        }

        if state.live > 0 && state.blank > 0 {
            let mag_val = cfg.item_values[ItemKey::Mag.index()] * item_scale;
            let phone_val = cfg.item_values[ItemKey::Phone.index()] * item_scale;
            if state.known[0] != 0 {
                score += mag_val * 0.55;
            }
            for i in 1..total {
                if state.known[i] != 0 {
                    score += phone_val * 0.65;
                }
            }
            if state.opp_slot0 != SlotKnowledge::Unknown {
                score -= mag_val * 0.55;
            }
        }
    }

    let dealer_item_val =
        evaluate_side_items(&state.dealer_items, state.dealer_hp, max_hp, item_scale, cfg);
    let player_item_val =
        evaluate_side_items(&state.player_items, state.player_hp, max_hp, item_scale, cfg);
    score += dealer_item_val - player_item_val;

    1.0 / (1.0 + (-cfg.sigmoid_k * score).exp())
}
