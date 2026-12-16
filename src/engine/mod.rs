pub mod constants;
pub mod heuristic;
pub mod probability;
pub mod solver;
pub mod transition;
pub mod types;

#[cfg(test)]
mod tests {
    use super::solver::{solve_deep_parallel, solve_with_options, ExactMemo};
    use super::types::{
        ActionKind, GameState, ItemCounts, ItemKey, ShootTarget, SlotKnowledge, TurnOwner,
        MAX_SHELLS,
    };

    fn make_state(
        max_hp: u8,
        dealer_hp: u8,
        player_hp: u8,
        live: u8,
        blank: u8,
        known_slice: &[u8],
        dealer_items: &[(ItemKey, u8)],
        player_items: &[(ItemKey, u8)],
    ) -> GameState {
        let mut known = [0u8; MAX_SHELLS];
        for (i, &v) in known_slice.iter().take(MAX_SHELLS).enumerate() {
            known[i] = v;
        }
        let mut di = ItemCounts::empty();
        for &(k, c) in dealer_items {
            di.set(k, c);
        }
        let mut pi = ItemCounts::empty();
        for &(k, c) in player_items {
            pi.set(k, c);
        }
        GameState {
            max_hp,
            dealer_hp,
            player_hp,
            live,
            blank,
            known,
            opp_slot0: SlotKnowledge::Unknown,
            is_inverted: false,
            is_sawed: false,
            dealer_cuff: 0,
            player_cuff: 0,
            turn: TurnOwner::Dealer,
            dealer_goes_first: false,
            dealer_items: di,
            player_items: pi,
        }
    }

    fn find_ev(res: &super::types::SolveResult, kind: ActionKind) -> Option<f64> {
        res.ranked.iter().find(|r| r.action.kind == kind).map(|r| r.ev)
    }

    #[test]
    fn dealer_mag_saw_inv_exact_lethal() {
        // Dealer 1 HP, Human 2 HP, 1L 1B unknown; Dealer has Mag, Saw, Inv -> 100% Dealer win!
        // Blind Inv must be strictly < 100% (proving original shell deduction works on blind invert).
        let state = make_state(
            4,
            1,
            2,
            1,
            1,
            &[],
            &[(ItemKey::Mag, 1), (ItemKey::Saw, 1), (ItemKey::Inv, 1)],
            &[],
        );
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 100_000, &mut memo);
        let mag_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Mag }).unwrap();
        let saw_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Saw }).unwrap();
        let inv_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Inv }).unwrap();

        assert!((mag_ev - 1.0).abs() < 1e-6, "Mag should be 100%, got {mag_ev}");
        assert!((saw_ev - 1.0).abs() < 1e-6, "Saw should be 100%, got {saw_ev}");
        assert!(inv_ev < 0.85, "Blind Inv must be < 85%, got {inv_ev}");
        assert_eq!(
            res.ranked[0].action.kind,
            ActionKind::Item { item: ItemKey::Mag },
            "Info-first tie-breaker must pick Mag over Saw"
        );
    }

    #[test]
    fn dealer_beer_preserves_saw_for_lethal() {
        // Dealer 1 HP, Human 2 HP, 1L 1B with known slot 0 = Blank, already sawed, Dealer has Beer
        let mut state = make_state(4, 1, 2, 1, 1, &[2], &[(ItemKey::Beer, 1)], &[]);
        state.is_sawed = true;
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 100_000, &mut memo);
        let beer_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Beer }).unwrap();
        let self_ev = find_ev(
            &res,
            ActionKind::Shoot {
                target: ShootTarget::SelfTarget,
            },
        )
        .unwrap();
        assert!((beer_ev - 1.0).abs() < 1e-6, "Beer preserves saw -> 100%, got {beer_ev}");
        assert!(self_ev < 0.99, "Shoot self resets saw -> < 100%, got {self_ev}");
        assert_eq!(res.ranked[0].action.kind, ActionKind::Item { item: ItemKey::Beer });
    }

    #[test]
    fn dealer_full_hp_steals_human_cig_to_deny_heal() {
        // Dealer 3/3 HP, Human 2/3 HP, 3L 0B; Dealer has Adrenaline, Human has Cig.
        // Optimal Human WILL smoke Cig on Human's turn -> Dealer MUST steal Cig at full HP!
        let state = make_state(
            3,
            3,
            2,
            3,
            0,
            &[],
            &[(ItemKey::Adrenaline, 1)],
            &[(ItemKey::Cig, 1)],
        );
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 100_000, &mut memo);
        let steal_cig = find_ev(
            &res,
            ActionKind::Adrenaline {
                steal: ItemKey::Cig,
            },
        )
        .expect("Dealer must consider full-HP steal cig");
        let shoot_plr = find_ev(
            &res,
            ActionKind::Shoot {
                target: ShootTarget::Opponent,
            },
        )
        .unwrap();
        assert!((steal_cig - 1.0).abs() < 1e-6, "Steal cig = 100%, got {steal_cig}");
        assert!(shoot_plr < 0.99, "Direct shoot lets Human heal -> < 100%, got {shoot_plr}");
        assert_eq!(
            res.ranked[0].action.kind,
            ActionKind::Adrenaline {
                steal: ItemKey::Cig
            }
        );
    }

    #[test]
    fn dealer_defends_against_optimal_human_lethal_combo() {
        // Adversarial MIN test!
        // Dealer 2 HP, Human 2 HP, 1L 1B (unknown).
        // Dealer has Adrenaline; Human has Saw + Mag.
        // Against a dumb opponent, Dealer wouldn't fear Human's Saw+Mag;
        // against optimal MIN Human, if Dealer passes turn without disarming Human, Human wins!
        // Stealing Human's Mag or Saw MUST drastically outperform shooting blind.
        let state = make_state(
            4,
            2,
            2,
            1,
            1,
            &[],
            &[(ItemKey::Adrenaline, 1)],
            &[(ItemKey::Mag, 1), (ItemKey::Saw, 1)],
        );
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 200_000, &mut memo);
        let steal_saw = find_ev(
            &res,
            ActionKind::Adrenaline {
                steal: ItemKey::Saw,
            },
        )
        .unwrap();
        let steal_mag = find_ev(
            &res,
            ActionKind::Adrenaline {
                steal: ItemKey::Mag,
            },
        )
        .unwrap();
        let shoot_plr = find_ev(
            &res,
            ActionKind::Shoot {
                target: ShootTarget::Opponent,
            },
        )
        .unwrap();
        assert!(
            steal_saw > shoot_plr + 0.30 && steal_saw > steal_mag + 0.20,
            "Adversarial Dealer must steal Human's Saw for 50% instant lethal + disarm ({steal_saw:.3}) over steal Mag ({steal_mag:.3}) and blind shoot ({shoot_plr:.3})"
        );
        assert_eq!(
            res.ranked[0].action.kind,
            ActionKind::Adrenaline {
                steal: ItemKey::Saw
            },
            "Top action should steal Human's Saw! ranked={:?}",
            res.ranked
                .iter()
                .take(4)
                .map(|r| (&r.action.label, r.ev))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn dealer_inverts_live_to_blank_to_keep_turn_and_win() {
        // Bidirectional inverter test!
        // Dealer 1 HP, Human 1 HP, 2L 0B, Dealer knows slot 0 = Live, wait — on 2L 0B Dealer just shoots Human!
        // Better scenario: Dealer 1 HP, Human 2 HP, 2L 0B (known Live), Dealer has Inv + Saw, Human has nothing.
        // Actually even cleaner: Dealer 1 HP, Human 2 HP, 2L 0B, Dealer has Inv (only) — if Dealer shoots Human -> Human 1 HP -> Human shoots Dealer (1L 0B) -> Dealer DIES (0%)!
        // If Dealer inverts Live -> Blank and shoots SELF -> keeps turn, remaining 1L 0B, shoots Human -> Human 1 HP -> reload!
        // Wait: 2L 0B -> Invert slot 0 (1L 1B, slot 0 = Blank) -> shoot self (keeps turn, 1L 0B) -> shoot Human (Human 1 HP, reload, Dealer survives with ~40%+ instead of 0%!).
        let state = make_state(2, 1, 2, 2, 0, &[1], &[(ItemKey::Inv, 1)], &[]);
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 100_000, &mut memo);
        let inv_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Inv }).unwrap();
        let shoot_ev = find_ev(
            &res,
            ActionKind::Shoot {
                target: ShootTarget::Opponent,
            },
        )
        .unwrap();
        assert!(shoot_ev <= 1e-6, "Shooting directly dies to next Live shell (0%), got {shoot_ev}");
        assert!(
            inv_ev > 0.05,
            "Inverting Live->Blank and shooting self saves Dealer from 0% death! got {inv_ev}"
        );
        assert_eq!(res.ranked[0].action.kind, ActionKind::Item { item: ItemKey::Inv });
    }

    #[test]
    fn dealer_peeks_with_stolen_mag_before_saw_or_inv() {
        // Anti-regression for combo ordering: Dealer has Saw + Inv + Adrenaline, Human has Mag
        for (live, blank) in [(1, 1), (2, 1), (1, 2), (2, 2), (1, 3)] {
            let state = make_state(
                4,
                3,
                3,
                live,
                blank,
                &[],
                &[
                    (ItemKey::Saw, 1),
                    (ItemKey::Inv, 1),
                    (ItemKey::Adrenaline, 1),
                ],
                &[(ItemKey::Mag, 1)],
            );
            let mut memo = ExactMemo::default();
            let res = solve_deep_parallel(&state, 150, &mut memo);
            assert_eq!(
                res.ranked[0].action.kind,
                ActionKind::Adrenaline {
                    steal: ItemKey::Mag
                },
                "Board {live}L{blank}B should steal Mag first, got {:?}",
                res.ranked
                    .iter()
                    .take(4)
                    .map(|r| (&r.action.label, r.ev))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn dealer_exact_cache_never_polluted_after_heavy_truncated_board() {
        let mut memo = ExactMemo::default();
        let heavy = make_state(
            4,
            4,
            4,
            4,
            4,
            &[],
            &[
                (ItemKey::Mag, 1),
                (ItemKey::Saw, 1),
                (ItemKey::Beer, 1),
                (ItemKey::Cuff, 1),
                (ItemKey::Cig, 1),
                (ItemKey::Inv, 1),
                (ItemKey::Adrenaline, 1),
                (ItemKey::Phone, 1),
            ],
            &[
                (ItemKey::Mag, 1),
                (ItemKey::Saw, 1),
                (ItemKey::Beer, 1),
                (ItemKey::Cuff, 1),
                (ItemKey::Cig, 1),
                (ItemKey::Med, 1),
                (ItemKey::Adrenaline, 1),
            ],
        );
        let heavy_res = solve_deep_parallel(&heavy, 250, &mut memo);
        println!(
            "[BENCH] Hardcore Endless 4L4B (8v7) 250ms -> D{} | {} nodes ({:.2}M/s) | trunc={} | top={} ({:.2}%)",
            heavy_res.depth_reached,
            heavy_res.nodes_visited,
            (heavy_res.nodes_visited as f64) / (heavy_res.ms.max(0.01) * 1000.0),
            heavy_res.truncated,
            heavy_res.ranked[0].action.label,
            heavy_res.ranked[0].ev * 100.0,
        );
        assert!(heavy_res.nodes_visited > 50_000);

        // Now solve exact lethal board reusing the SAME memo -> must stay exact 100.0%!
        let lethal = make_state(
            4,
            1,
            2,
            1,
            1,
            &[],
            &[(ItemKey::Mag, 1), (ItemKey::Saw, 1), (ItemKey::Inv, 1)],
            &[],
        );
        let res = solve_with_options(&lethal, 100_000, &mut memo);
        assert!(!res.truncated, "Exact board must not be truncated after heavy solve");
        assert!((res.dealer_win_prob - 1.0).abs() < 1e-6);
    }

    #[test]
    fn dealer_burner_phone_on_two_shells_deduces_slot0() {
        // 1L 1B, Dealer 1 HP, Human 2 HP, Dealer has Phone + Saw + Inv (no Mag).
        // Phone reveals slot 1 -> immediately deduces slot 0 -> 100% lethal!
        let state = make_state(
            4,
            1,
            2,
            1,
            1,
            &[],
            &[(ItemKey::Phone, 1), (ItemKey::Saw, 1), (ItemKey::Inv, 1)],
            &[],
        );
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 100_000, &mut memo);
        let phone_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Phone }).unwrap();
        assert!((phone_ev - 1.0).abs() < 1e-6, "Phone on 1L1B deduces slot 0 -> 100%, got {phone_ev}");
    }

    #[test]
    fn dealer_gambles_medicine_at_1hp_only_when_desperate() {
        // Dealer 1/4 HP, Human 4/4 HP, 1L 0B (known Live), Dealer has Med only, no other items.
        // Wait: if Dealer shoots Human -> Human 3 HP, reload -> Dealer 1 HP vs Human 3 HP (very bad, ~10%).
        // Taking Med first: 50% heal to 3/4 HP (then shoot Human -> 3v3 reload ~44%), 50% die (0%).
        // Expected value of Med = 0.5 * 0.44 = 22% vs direct shoot ~10% -> Dealer MUST gamble Med!
        let state = make_state(4, 1, 4, 1, 0, &[1], &[(ItemKey::Med, 1)], &[]);
        let mut memo = ExactMemo::default();
        let res = solve_with_options(&state, 100_000, &mut memo);
        let med_ev = find_ev(&res, ActionKind::Item { item: ItemKey::Med }).unwrap();
        let shoot_ev = find_ev(
            &res,
            ActionKind::Shoot {
                target: ShootTarget::Opponent,
            },
        )
        .unwrap();
        assert!(
            med_ev > shoot_ev,
            "At 1v4 HP desperate state, 50% Med (+2 HP) ({med_ev:.3}) should beat shooting directly ({shoot_ev:.3})"
        );
    }

    #[test]
    fn dealer_goes_first_increases_reload_ev_and_separates_cache() {
        let mut s_plr_first = make_state(4, 2, 2, 0, 1, &[2], &[], &[]);
        s_plr_first.dealer_goes_first = false;
        let mut s_dlr_first = s_plr_first;
        s_dlr_first.dealer_goes_first = true;

        let mut memo = ExactMemo::default();
        let r_plr = solve_with_options(&s_plr_first, 50_000, &mut memo);
        let r_dlr = solve_with_options(&s_dlr_first, 50_000, &mut memo);

        assert!(
            r_dlr.dealer_win_prob > 0.5 && r_plr.dealer_win_prob < 0.5,
            "Reload EV must favor Dealer when dealer_goes_first=true ({:.3}) vs false ({:.3})",
            r_dlr.dealer_win_prob,
            r_plr.dealer_win_prob
        );
    }

    #[test]
    fn dealer_never_cuffs_or_shoots_player_on_guaranteed_blanks() {
        // Scenario A: 0L 2B with Cuff -> MUST shoot self, NEVER cuff or shoot player
        let s0 = make_state(4, 3, 3, 0, 2, &[], &[(ItemKey::Cuff, 1)], &[]);
        let mut memo = ExactMemo::default();
        let r0 = solve_with_options(&s0, 100_000, &mut memo);
        assert_eq!(
            r0.ranked[0].action.kind,
            ActionKind::Shoot {
                target: ShootTarget::SelfTarget
            },
            "0L2B must shoot self, got {:?}",
            r0.ranked.iter().map(|r| (&r.action.label, r.ev)).collect::<Vec<_>>()
        );

        // Scenario B: 1L 2B with Phone knowing slot 2 = Live, even when player is already cuffed -> MUST shoot self!
        let mut s1 = make_state(4, 3, 3, 1, 2, &[0, 0, 1], &[], &[]);
        s1.player_cuff = 1;
        let r1 = solve_with_options(&s1, 100_000, &mut memo);
        assert_eq!(
            r1.ranked[0].action.kind,
            ActionKind::Shoot {
                target: ShootTarget::SelfTarget
            },
            "1L2B known=[0,0,1] with player_cuff=1 must shoot self, got {:?}",
            r1.ranked.iter().map(|r| (&r.action.label, r.ev)).collect::<Vec<_>>()
        );

        // Scenario C: 0L 2B with Inv + Saw + Cuff -> Inv comes before Cuff (never wastes Cuff before Inv!)
        let s2 = make_state(
            4,
            3,
            2,
            0,
            2,
            &[],
            &[(ItemKey::Cuff, 1), (ItemKey::Inv, 1), (ItemKey::Saw, 1)],
            &[],
        );
        let r2 = solve_with_options(&s2, 100_000, &mut memo);
        assert_ne!(
            r2.ranked[0].action.kind,
            ActionKind::Item {
                item: ItemKey::Cuff
            },
            "0L2B with Inv+Saw+Cuff must never waste Cuff on a blank before inverting"
        );
        assert!((r2.dealer_win_prob - 1.0).abs() < 1e-6);
    }

    #[test]
    fn apply_inverter_on_known_slot_deduces_remaining_slots_without_leaking_opp_read() {
        let s = make_state(4, 3, 3, 1, 2, &[1, 0, 0], &[], &[]);
        let inv_s = super::transition::apply_inverter_effect(&s);
        assert_eq!(inv_s.live, 0);
        assert_eq!(inv_s.blank, 3);
        assert_eq!(inv_s.known[..3], [2, 2, 2]);

        let mut h = make_state(4, 3, 3, 1, 1, &[0, 0], &[], &[]);
        h.turn = TurnOwner::Player;
        h.opp_slot0 = SlotKnowledge::Live;
        let inv_h = super::transition::apply_inverter_effect(&h);
        assert_eq!(inv_h.opp_slot0, SlotKnowledge::Blank);
        assert_eq!(inv_h.known[..2], [0, 0]);
    }

    #[test]
    fn alpha_beta_star1_matches_unpruned_expectiminimax_oracle() {
        use rustc_hash::FxHashMap;
        use super::heuristic::evaluate_heuristic;
        use super::probability::deduce_known_slots;
        use super::solver::{serialize_state, StateKey};
        use super::transition::{get_action_transitions, get_legal_actions};

        fn oracle_eval(state: &GameState, memo: &mut FxHashMap<StateKey, f64>) -> f64 {
            if state.player_hp == 0 {
                return 1.0;
            }
            if state.dealer_hp == 0 {
                return 0.0;
            }
            if state.total_shells() == 0 {
                return evaluate_heuristic(state);
            }
            let key = serialize_state(state);
            if let Some(&v) = memo.get(&key) {
                return v;
            }
            let actions = get_legal_actions(state);
            if actions.is_empty() {
                return evaluate_heuristic(state);
            }
            let is_max = state.turn == TurnOwner::Dealer;
            let mut best = if is_max { -1.0_f64 } else { 2.0_f64 };
            for a in &actions {
                let branches = get_action_transitions(state, a);
                let mut ev = 0.0;
                for b in &branches {
                    ev += b.prob * oracle_eval(&b.next_state, memo);
                }
                if is_max {
                    best = best.max(ev);
                } else {
                    best = best.min(ev);
                }
            }
            memo.insert(key, best);
            best
        }

        let mut cases = vec![
            make_state(
                4,
                3,
                3,
                2,
                1,
                &[],
                &[(ItemKey::Mag, 1), (ItemKey::Saw, 1), (ItemKey::Inv, 1), (ItemKey::Cuff, 1)],
                &[(ItemKey::Cig, 1), (ItemKey::Saw, 1), (ItemKey::Adrenaline, 1)],
            ),
            make_state(
                4,
                3,
                2,
                1,
                2,
                &[],
                &[(ItemKey::Beer, 1), (ItemKey::Inv, 1), (ItemKey::Med, 1), (ItemKey::Adrenaline, 1)],
                &[(ItemKey::Mag, 1), (ItemKey::Cuff, 1), (ItemKey::Cig, 1)],
            ),
            make_state(
                3,
                2,
                3,
                2,
                2,
                &[],
                &[(ItemKey::Saw, 1), (ItemKey::Cuff, 1), (ItemKey::Cig, 1), (ItemKey::Phone, 1)],
                &[(ItemKey::Beer, 1), (ItemKey::Inv, 1), (ItemKey::Med, 1)],
            ),
            make_state(
                4,
                2,
                2,
                2,
                1,
                &[],
                &[(ItemKey::Adrenaline, 1), (ItemKey::Saw, 1), (ItemKey::Beer, 1)],
                &[(ItemKey::Mag, 1), (ItemKey::Inv, 1), (ItemKey::Cuff, 1)],
            ),
        ];
        cases[2].dealer_goes_first = true;

        for (idx, mut s) in cases.into_iter().enumerate() {
            deduce_known_slots(&mut s);
            let mut oracle_memo = FxHashMap::default();
            let mut solver_memo = ExactMemo::default();
            let res = solve_with_options(&s, 2_000_000, &mut solver_memo);
            assert!(!res.truncated, "Oracle case {idx} should solve completely");

            for ranked in &res.ranked {
                let branches = get_action_transitions(&s, &ranked.action);
                let oracle_ev: f64 = branches
                    .iter()
                    .map(|b| b.prob * oracle_eval(&b.next_state, &mut oracle_memo))
                    .sum();
                assert!(
                    (ranked.ev - oracle_ev).abs() < 1e-9,
                    "Case {idx} action {} diverged: solver={:.12} oracle={:.12}",
                    ranked.action.label,
                    ranked.ev,
                    oracle_ev
                );
            }

            let mut par_memo = ExactMemo::default();
            let par_res = solve_deep_parallel(&s, 250, &mut par_memo);
            assert!(
                (par_res.dealer_win_prob - res.dealer_win_prob).abs() < 1e-9,
                "Case {idx} parallel diverged: par={:.12} seq={:.12}",
                par_res.dealer_win_prob,
                res.dealer_win_prob
            );
        }
    }
}
