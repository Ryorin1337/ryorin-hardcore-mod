use super::constants::{MED_DAMAGE_AMOUNT, MED_HEAL_AMOUNT, MED_HEAL_PROB};
use super::probability::{
    actor_knows_slot0, deduce_known_slots, get_actor_perceived_slot0_live_prob,
    get_physical_slot0_live_prob, get_unknown_later_slot_indices, get_unknown_later_slot_live_prob,
    is_prob_stochastic, pop_slot0, resolve_mag_reveal, EPS,
};
use super::types::{
    Action, ActionKind, GameState, ItemKey, ShootTarget, SlotKnowledge, TurnOwner,
};

#[derive(Clone, Debug)]
pub struct ActionBranch {
    pub prob: f64,
    pub next_state: GameState,
}

/// Resolve turn ownership & 3-state handcuff cooldown after a shot.
#[inline]
pub fn resolve_turn_after_shot(
    mut next: GameState,
    shooter: TurnOwner,
    hit_self_blank: bool,
) -> GameState {
    if next.player_hp == 0 || next.dealer_hp == 0 || next.total_shells() == 0 {
        return next;
    }
    if hit_self_blank {
        next.turn = shooter;
        return next;
    }

    match shooter {
        TurnOwner::Dealer => {
            if next.dealer_cuff == 2 {
                next.dealer_cuff = 0;
            }
            if next.player_cuff == 1 {
                next.player_cuff = 2;
                next.turn = TurnOwner::Dealer;
            } else {
                next.turn = TurnOwner::Player;
            }
        }
        TurnOwner::Player => {
            if next.player_cuff == 2 {
                next.player_cuff = 0;
            }
            if next.dealer_cuff == 1 {
                next.dealer_cuff = 2;
                next.turn = TurnOwner::Player;
            } else {
                next.turn = TurnOwner::Dealer;
            }
        }
    }

    next
}

/// Apply a shotgun shot (always resets `is_sawed = false`).
#[inline]
pub fn apply_shot(
    state: &GameState,
    shooter: TurnOwner,
    victim: TurnOwner,
    actual_is_live: bool,
) -> GameState {
    let dmg = if state.is_sawed { 2 } else { 1 };
    let mut next = pop_slot0(state, actual_is_live, true);

    if actual_is_live {
        match victim {
            TurnOwner::Dealer => next.dealer_hp = next.dealer_hp.saturating_sub(dmg),
            TurnOwner::Player => next.player_hp = next.player_hp.saturating_sub(dmg),
        }
    }

    let hit_self_blank = !actual_is_live && shooter == victim;
    resolve_turn_after_shot(next, shooter, hit_self_blank)
}

/// Bidirectional inverter effect (works identically for Dealer and Human, including blind invert & live->blank).
#[inline]
pub fn apply_inverter_effect(state: &GameState) -> GameState {
    let mut next = *state;

    if next.total_shells() > 0 && next.known[0] != 0 {
        if next.is_inverted {
            next.is_inverted = false;
        } else if next.known[0] == 1 {
            next.known[0] = 2;
            next.live = next.live.saturating_sub(1);
            next.blank = next.blank.saturating_add(1);
            if next.opp_slot0 == SlotKnowledge::Live {
                next.opp_slot0 = SlotKnowledge::Blank;
            }
        } else {
            next.known[0] = 1;
            next.blank = next.blank.saturating_sub(1);
            next.live = next.live.saturating_add(1);
            if next.opp_slot0 == SlotKnowledge::Blank {
                next.opp_slot0 = SlotKnowledge::Live;
            }
        }
        deduce_known_slots(&mut next);
        return next;
    }

    if next.opp_slot0 != SlotKnowledge::Unknown {
        if next.is_inverted {
            next.is_inverted = false;
        } else if next.opp_slot0 == SlotKnowledge::Live {
            next.opp_slot0 = SlotKnowledge::Blank;
            next.live = next.live.saturating_sub(1);
            next.blank = next.blank.saturating_add(1);
        } else {
            next.opp_slot0 = SlotKnowledge::Live;
            next.blank = next.blank.saturating_sub(1);
            next.live = next.live.saturating_add(1);
        }
        return next;
    }

    next.is_inverted = !next.is_inverted;
    next
}

/// Generate all legal actions for the active turn owner (symmetric for Dealer MAX and Human MIN).
/// Strictly respects information asymmetry: Human never reads Dealer's private `known[]`.
pub fn get_legal_actions(state: &GameState) -> Vec<Action> {
    let total = state.total_shells();
    if state.dealer_hp == 0 || state.player_hp == 0 || total == 0 {
        return Vec::new();
    }

    let actor = state.turn;
    let mut actions = Vec::with_capacity(16);
    let ai = state.actor_items(actor);
    let oi = state.opponent_items(actor);
    let actor_hp = state.actor_hp(actor);
    let opp_cuff = state.opponent_cuff(actor);
    let knows_slot0 = actor_knows_slot0(state, actor);
    let p_perceived = get_actor_perceived_slot0_live_prob(state, actor);
    let perceived_stochastic = is_prob_stochastic(p_perceived);
    let p_physical = get_physical_slot0_live_prob(state);
    let physical_stochastic = is_prob_stochastic(p_physical);
    let opp_has_adr = oi.get(ItemKey::Adrenaline) > 0;
    let can_heal = actor_hp < state.max_hp;

    // Burner Phone: modeled on Dealer turns (where we track all 8 known[] slots).
    let (unknown_later_len, phone_stochastic) = if actor == TurnOwner::Dealer
        && total >= 2
        && (ai.get(ItemKey::Phone) > 0
            || (ai.get(ItemKey::Adrenaline) > 0 && oi.get(ItemKey::Phone) > 0))
    {
        let (_, len) = get_unknown_later_slot_indices(state);
        let p_later = if len > 0 {
            get_unknown_later_slot_live_prob(state)
        } else {
            0.0
        };
        let stoch = len > 0 && (len > 1 || is_prob_stochastic(p_later));
        (len, stoch)
    } else {
        (0, false)
    };

    // 1. Magnifying Glass (own)
    if ai.get(ItemKey::Mag) > 0
        && !knows_slot0
        && (perceived_stochastic || (opp_has_adr && state.live > 0 && state.blank > 0))
    {
        actions.push(Action {
            kind: ActionKind::Item { item: ItemKey::Mag },
            label: "use:mag".into(),
            stochastic: physical_stochastic,
        });
    }

    // 2. Adrenaline -> Steal Magnifying Glass (top-priority info action when slot 0 is unknown)
    if ai.get(ItemKey::Adrenaline) > 0
        && oi.get(ItemKey::Mag) > 0
        && !knows_slot0
        && perceived_stochastic
    {
        actions.push(Action {
            kind: ActionKind::Adrenaline {
                steal: ItemKey::Mag,
            },
            label: "steal:mag".into(),
            stochastic: physical_stochastic,
        });
    }

    // 3. Handcuffs: never waste own Cuff when slot 0 is a guaranteed blank (shoot self first, or invert/beer first)
    if ai.get(ItemKey::Cuff) > 0 && opp_cuff == 0 && total > 1 && p_perceived > EPS {
        actions.push(Action {
            kind: ActionKind::Item {
                item: ItemKey::Cuff,
            },
            label: "use:cuff".into(),
            stochastic: false,
        });
    }

    // 4. Handsaw
    if ai.get(ItemKey::Saw) > 0
        && !state.is_sawed
        && (p_perceived > EPS
            || ai.get(ItemKey::Inv) > 0
            || ai.get(ItemKey::Beer) > 0
            || opp_has_adr
            || (ai.get(ItemKey::Adrenaline) > 0
                && (oi.get(ItemKey::Inv) > 0 || oi.get(ItemKey::Beer) > 0)))
    {
        actions.push(Action {
            kind: ActionKind::Item { item: ItemKey::Saw },
            label: "use:saw".into(),
            stochastic: false,
        });
    }

    // 5. Inverter
    if ai.get(ItemKey::Inv) > 0 && !state.is_inverted {
        actions.push(Action {
            kind: ActionKind::Item { item: ItemKey::Inv },
            label: "use:inv".into(),
            stochastic: false,
        });
    }

    // 6. Own Cigarettes (heal when damaged; allow full-HP anti-steal if opponent holds adrenaline)
    if ai.get(ItemKey::Cig) > 0 && (can_heal || opp_has_adr) {
        actions.push(Action {
            kind: ActionKind::Item { item: ItemKey::Cig },
            label: "use:cig".into(),
            stochastic: false,
        });
    }

    // 7. Adrenaline steals (all stealable opponent items, including full-HP cig deny!)
    if ai.get(ItemKey::Adrenaline) > 0 {
        for steal in ItemKey::STEALABLE {
            if oi.get(steal) == 0 {
                continue;
            }
            if steal == ItemKey::Mag && !knows_slot0 && perceived_stochastic {
                continue; // already emitted at top
            }
            if steal == ItemKey::Saw && state.is_sawed {
                continue;
            }
            if steal == ItemKey::Cuff && (opp_cuff != 0 || total <= 1 || (p_perceived <= EPS && state.live > 0)) {
                continue;
            }
            if steal == ItemKey::Inv && state.is_inverted {
                continue;
            }
            if steal == ItemKey::Phone && (actor != TurnOwner::Dealer || unknown_later_len == 0) {
                continue;
            }

            let stochastic = match steal {
                ItemKey::Mag => !knows_slot0 && physical_stochastic,
                ItemKey::Beer => physical_stochastic,
                ItemKey::Med => true,
                ItemKey::Phone => phone_stochastic,
                _ => false,
            };

            actions.push(Action {
                kind: ActionKind::Adrenaline { steal },
                label: format!("steal:{}", steal.short_en()),
                stochastic,
            });
        }
    }

    // 8. Beer (preserves is_sawed unless magazine empties!)
    if ai.get(ItemKey::Beer) > 0 {
        actions.push(Action {
            kind: ActionKind::Item {
                item: ItemKey::Beer,
            },
            label: "use:beer".into(),
            stochastic: physical_stochastic,
        });
    }

    // 9. Burner Phone (Dealer only)
    if actor == TurnOwner::Dealer && ai.get(ItemKey::Phone) > 0 && unknown_later_len > 0 {
        actions.push(Action {
            kind: ActionKind::Item {
                item: ItemKey::Phone,
            },
            label: "use:phone".into(),
            stochastic: phone_stochastic,
        });
    }

    // 10. Expired Medicine (only when damaged; solver accurately evaluates 50% +2 / 50% -1 death risk)
    if ai.get(ItemKey::Med) > 0 && can_heal {
        actions.push(Action {
            kind: ActionKind::Item { item: ItemKey::Med },
            label: "use:med".into(),
            stochastic: true,
        });
    }

    // 11. Shoot Opponent / Shoot Self (ordered smartly for faster Alpha-Beta cutoffs!)
    let shoot_opp = Action {
        kind: ActionKind::Shoot {
            target: ShootTarget::Opponent,
        },
        label: if actor == TurnOwner::Dealer {
            "shoot:player".into()
        } else {
            "shoot:dealer".into()
        },
        stochastic: physical_stochastic,
    };
    let shoot_self = Action {
        kind: ActionKind::Shoot {
            target: ShootTarget::SelfTarget,
        },
        label: "shoot:self".into(),
        stochastic: physical_stochastic,
    };

    if p_perceived < 0.5 - EPS {
        actions.push(shoot_self);
        actions.push(shoot_opp);
    } else {
        actions.push(shoot_opp);
        actions.push(shoot_self);
    }

    actions
}

/// Expand item effect for `actor` (item count already deducted).
pub fn expand_item_effect(mut base: GameState, actor: TurnOwner, item: ItemKey) -> Vec<ActionBranch> {
    match item {
        ItemKey::Cig => {
            match actor {
                TurnOwner::Dealer => {
                    base.dealer_hp = (base.dealer_hp + 1).min(base.max_hp);
                }
                TurnOwner::Player => {
                    base.player_hp = (base.player_hp + 1).min(base.max_hp);
                }
            }
            vec![ActionBranch {
                prob: 1.0,
                next_state: base,
            }]
        }
        ItemKey::Saw => {
            base.is_sawed = true;
            vec![ActionBranch {
                prob: 1.0,
                next_state: base,
            }]
        }
        ItemKey::Cuff => {
            base.set_opponent_cuff(actor, 1);
            vec![ActionBranch {
                prob: 1.0,
                next_state: base,
            }]
        }
        ItemKey::Inv => {
            let next = apply_inverter_effect(&base);
            vec![ActionBranch {
                prob: 1.0,
                next_state: next,
            }]
        }
        ItemKey::Mag => {
            let p_live = get_physical_slot0_live_prob(&base);
            let mut branches = Vec::with_capacity(2);
            if p_live > EPS {
                branches.push(ActionBranch {
                    prob: p_live,
                    next_state: resolve_mag_reveal(&base, actor, true),
                });
            }
            if 1.0 - p_live > EPS {
                branches.push(ActionBranch {
                    prob: 1.0 - p_live,
                    next_state: resolve_mag_reveal(&base, actor, false),
                });
            }
            branches
        }
        ItemKey::Beer => {
            let p_live = get_physical_slot0_live_prob(&base);
            let mut branches = Vec::with_capacity(2);
            if p_live > EPS {
                branches.push(ActionBranch {
                    prob: p_live,
                    next_state: pop_slot0(&base, true, false),
                });
            }
            if 1.0 - p_live > EPS {
                branches.push(ActionBranch {
                    prob: 1.0 - p_live,
                    next_state: pop_slot0(&base, false, false),
                });
            }
            branches
        }
        ItemKey::Med => {
            let mut hurt = base;
            match actor {
                TurnOwner::Dealer => {
                    hurt.dealer_hp = hurt.dealer_hp.saturating_sub(MED_DAMAGE_AMOUNT);
                    base.dealer_hp = (base.dealer_hp + MED_HEAL_AMOUNT).min(base.max_hp);
                }
                TurnOwner::Player => {
                    hurt.player_hp = hurt.player_hp.saturating_sub(MED_DAMAGE_AMOUNT);
                    base.player_hp = (base.player_hp + MED_HEAL_AMOUNT).min(base.max_hp);
                }
            }
            vec![
                ActionBranch {
                    prob: MED_HEAL_PROB,
                    next_state: base,
                },
                ActionBranch {
                    prob: 1.0 - MED_HEAL_PROB,
                    next_state: hurt,
                },
            ]
        }
        ItemKey::Phone => {
            if actor != TurnOwner::Dealer {
                return vec![ActionBranch {
                    prob: 1.0,
                    next_state: base,
                }];
            }
            let (indices, len) = get_unknown_later_slot_indices(&base);
            if len == 0 {
                return vec![ActionBranch {
                    prob: 1.0,
                    next_state: base,
                }];
            }

            let slot_weight = 1.0 / (len as f64);
            let p_later_live = get_unknown_later_slot_live_prob(&base);
            let mut branches = Vec::with_capacity(len * 2);

            for &idx in &indices[..len] {
                if p_later_live > EPS {
                    let mut next = base;
                    next.known[idx] = 1;
                    deduce_known_slots(&mut next);
                    branches.push(ActionBranch {
                        prob: slot_weight * p_later_live,
                        next_state: next,
                    });
                }
                if 1.0 - p_later_live > EPS {
                    let mut next = base;
                    next.known[idx] = 2;
                    deduce_known_slots(&mut next);
                    branches.push(ActionBranch {
                        prob: slot_weight * (1.0 - p_later_live),
                        next_state: next,
                    });
                }
            }
            branches
        }
        ItemKey::Adrenaline => Vec::new(),
    }
}

/// Expand all probabilistic successor states for a legal action by `state.turn`.
pub fn get_action_transitions(state: &GameState, action: &Action) -> Vec<ActionBranch> {
    let actor = state.turn;
    match action.kind {
        ActionKind::Shoot { target } => {
            let p_live = get_physical_slot0_live_prob(state);
            let victim = match target {
                ShootTarget::Opponent => actor.opponent(),
                ShootTarget::SelfTarget => actor,
            };
            let mut branches = Vec::with_capacity(2);
            if p_live > EPS {
                branches.push(ActionBranch {
                    prob: p_live,
                    next_state: apply_shot(state, actor, victim, true),
                });
            }
            if 1.0 - p_live > EPS {
                branches.push(ActionBranch {
                    prob: 1.0 - p_live,
                    next_state: apply_shot(state, actor, victim, false),
                });
            }
            branches
        }
        ActionKind::Item { item } => {
            let mut base = *state;
            base.actor_items_mut(actor).dec(item);
            expand_item_effect(base, actor, item)
        }
        ActionKind::Adrenaline { steal } => {
            let mut base = *state;
            base.actor_items_mut(actor).dec(ItemKey::Adrenaline);
            base.opponent_items_mut(actor).dec(steal);
            expand_item_effect(base, actor, steal)
        }
    }
}
