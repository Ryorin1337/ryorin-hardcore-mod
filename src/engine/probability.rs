use super::types::{GameState, SlotKnowledge, TurnOwner, MAX_SHELLS};

pub const EPS: f64 = 1e-12;

#[inline]
pub fn count_known_shells(state: &GameState, start_index: usize) -> (u8, u8) {
    let total = state.total_shells().min(MAX_SHELLS);
    let mut known_live = 0u8;
    let mut known_blank = 0u8;
    let mut i = start_index;
    while i < total {
        match state.known[i] {
            1 => known_live += 1,
            2 => known_blank += 1,
            _ => {}
        }
        i += 1;
    }
    (known_live, known_blank)
}

/// Physical slot-0 live probability conditioned on Dealer's legal knowledge + any MIN-node Mag read.
#[inline]
pub fn get_physical_slot0_live_prob(state: &GameState) -> f64 {
    let total = state.total_shells();
    if total == 0 {
        return 0.0;
    }

    let orig_prob = if state.known[0] != 0 {
        if state.known[0] == 1 {
            1.0
        } else {
            0.0
        }
    } else if state.opp_slot0 != SlotKnowledge::Unknown {
        if state.opp_slot0 == SlotKnowledge::Live {
            1.0
        } else {
            0.0
        }
    } else {
        let (known_live, known_blank) = count_known_shells(state, 1);
        let rem_live = state.live.saturating_sub(known_live) as f64;
        let rem_blank = state.blank.saturating_sub(known_blank) as f64;
        let rem_total = rem_live + rem_blank;
        if rem_total > 0.0 {
            rem_live / rem_total
        } else {
            state.live as f64 / total as f64
        }
    };

    if state.is_inverted {
        1.0 - orig_prob
    } else {
        orig_prob
    }
}

/// Slot-0 live probability as perceived by `actor` (Human NEVER reads Dealer's private `known[]`).
#[inline]
pub fn get_actor_perceived_slot0_live_prob(state: &GameState, actor: TurnOwner) -> f64 {
    let total = state.total_shells();
    if total == 0 {
        return 0.0;
    }
    match actor {
        TurnOwner::Dealer => {
            let orig_prob = if state.known[0] != 0 {
                if state.known[0] == 1 {
                    1.0
                } else {
                    0.0
                }
            } else {
                let (known_live, known_blank) = count_known_shells(state, 1);
                let rem_live = state.live.saturating_sub(known_live) as f64;
                let rem_blank = state.blank.saturating_sub(known_blank) as f64;
                let rem_total = rem_live + rem_blank;
                if rem_total > 0.0 {
                    rem_live / rem_total
                } else {
                    state.live as f64 / total as f64
                }
            };
            if state.is_inverted {
                1.0 - orig_prob
            } else {
                orig_prob
            }
        }
        TurnOwner::Player => {
            let orig_prob = match state.opp_slot0 {
                SlotKnowledge::Live => 1.0,
                SlotKnowledge::Blank => 0.0,
                SlotKnowledge::Unknown => state.live as f64 / total as f64,
            };
            if state.is_inverted {
                1.0 - orig_prob
            } else {
                orig_prob
            }
        }
    }
}

/// Fill any logically forced slots into Dealer's `known[]` (100% fair public-count deduction):
/// - If all remaining `live` shells are already located in `known[]`, every unknown slot is Blank (2).
/// - If all remaining `blank` shells are already located in `known[]`, every unknown slot is Live (1).
#[inline]
pub fn deduce_known_slots(state: &mut GameState) {
    let total = state.total_shells().min(MAX_SHELLS);
    if total == 0 {
        return;
    }
    let (known_live, known_blank) = count_known_shells(state, 0);
    let rem_live = state.live.saturating_sub(known_live);
    let rem_blank = state.blank.saturating_sub(known_blank);
    if rem_live == 0 && rem_blank > 0 {
        let mut i = 0;
        while i < total {
            if state.known[i] == 0 {
                state.known[i] = 2;
            }
            i += 1;
        }
    } else if rem_blank == 0 && rem_live > 0 {
        let mut i = 0;
        while i < total {
            if state.known[i] == 0 {
                state.known[i] = 1;
            }
            i += 1;
        }
    }
}

#[inline]
pub fn actor_knows_slot0(state: &GameState, actor: TurnOwner) -> bool {
    match actor {
        TurnOwner::Dealer => {
            state.known[0] != 0
                || !is_prob_stochastic(get_actor_perceived_slot0_live_prob(state, TurnOwner::Dealer))
        }
        TurnOwner::Player => {
            state.opp_slot0 != SlotKnowledge::Unknown
                || state.live == 0
                || state.blank == 0
        }
    }
}

/// Conditional probability that a later unknown slot (index >= 1, for Dealer's Burner Phone) is live.
#[inline]
pub fn get_unknown_later_slot_live_prob(state: &GameState) -> f64 {
    let total = state.total_shells();
    if total == 0 {
        return 0.0;
    }
    let (known_live, known_blank) = count_known_shells(state, 0);
    let rem_live = state.live.saturating_sub(known_live) as f64;
    let rem_blank = state.blank.saturating_sub(known_blank) as f64;
    let rem_total = rem_live + rem_blank;
    if rem_total <= 0.0 {
        state.live as f64 / total as f64
    } else {
        rem_live / rem_total
    }
}

/// Indices of later slots (1..total) unknown to Dealer (for Dealer's Burner Phone).
/// Note: Steam `DealerIntelligence.gd` line 190-191 picks `randi_range(1, len - 1)` (clamping 8 -> 7).
#[inline]
pub fn get_unknown_later_slot_indices(state: &GameState) -> ([usize; MAX_SHELLS], usize) {
    let total = state.total_shells().min(MAX_SHELLS);
    let mut indices = [0usize; MAX_SHELLS];
    let mut len = 0usize;
    let mut i = 1;
    while i < total {
        if state.known[i] == 0 {
            indices[len] = i;
            len += 1;
        }
        i += 1;
    }
    (indices, len)
}

#[inline]
pub fn is_prob_stochastic(p: f64) -> bool {
    p > EPS && p < 1.0 - EPS
}

/// Consume slot 0 (shot or beer):
/// - If `is_inverted` is true, deducts the original pre-invert shell (`!actual_is_live`) from `live`/`blank`.
/// - Always clears `is_inverted` and `opp_slot0` and shifts `known` left by 1.
/// - Resets `is_sawed` on shot (`reset_saw = true`) or magazine reload, preserves it on beer mid-magazine.
/// - On magazine reload (`new_total == 0`), clears both cuffs and assigns turn to Human (`TurnOwner::Player`).
#[inline]
pub fn pop_slot0(state: &GameState, actual_is_live: bool, reset_saw: bool) -> GameState {
    let mut next = *state;
    let orig_is_live = if state.is_inverted {
        !actual_is_live
    } else {
        actual_is_live
    };

    if orig_is_live {
        next.live = next.live.saturating_sub(1);
    } else {
        next.blank = next.blank.saturating_sub(1);
    }

    let new_total = next.total_shells().min(MAX_SHELLS);
    let mut new_known = [0u8; MAX_SHELLS];
    let mut i = 0;
    while i < new_total {
        if i + 1 < MAX_SHELLS {
            new_known[i] = state.known[i + 1];
        }
        i += 1;
    }
    next.known = new_known;
    next.is_inverted = false;
    next.opp_slot0 = SlotKnowledge::Unknown;

    if reset_saw || new_total == 0 {
        next.is_sawed = false;
    }

    if new_total == 0 {
        next.dealer_cuff = 0;
        next.player_cuff = 0;
        next.turn = if next.dealer_goes_first {
            TurnOwner::Dealer
        } else {
            TurnOwner::Player
        };
    } else {
        deduce_known_slots(&mut next);
    }

    next
}

/// Resolve Magnifying Glass reveal for `viewer` (Dealer writes `known[0]`, Human writes `opp_slot0`).
#[inline]
pub fn resolve_mag_reveal(state: &GameState, viewer: TurnOwner, actual_is_live: bool) -> GameState {
    let mut next = *state;

    if state.is_inverted {
        next.is_inverted = false;
        if actual_is_live {
            next.blank = next.blank.saturating_sub(1);
            next.live = next.live.saturating_add(1);
        } else {
            next.live = next.live.saturating_sub(1);
            next.blank = next.blank.saturating_add(1);
        }
        if next.total_shells() > 0 && next.known[0] != 0 {
            next.known[0] = if actual_is_live { 1 } else { 2 };
        }
    }

    match viewer {
        TurnOwner::Dealer => {
            if next.total_shells() > 0 {
                next.known[0] = if actual_is_live { 1 } else { 2 };
                deduce_known_slots(&mut next);
            }
        }
        TurnOwner::Player => {
            next.opp_slot0 = if actual_is_live {
                SlotKnowledge::Live
            } else {
                SlotKnowledge::Blank
            };
        }
    }

    next
}

pub fn validate_state(state: &GameState) -> Result<(), String> {
    if state.max_hp < 1 || state.max_hp > 6 {
        return Err("max_hp must be between 1 and 6".into());
    }
    if state.dealer_hp > state.max_hp || state.player_hp > state.max_hp {
        return Err("hp exceeds max_hp".into());
    }
    let total = state.total_shells();
    if total > MAX_SHELLS {
        return Err("total shells exceed 8".into());
    }
    let (known_live, known_blank) = count_known_shells(state, 0);
    if known_live > state.live {
        return Err(format!(
            "known live ({known_live}) exceeds remaining live ({})",
            state.live
        ));
    }
    if known_blank > state.blank {
        return Err(format!(
            "known blank ({known_blank}) exceeds remaining blank ({})",
            state.blank
        ));
    }
    Ok(())
}
