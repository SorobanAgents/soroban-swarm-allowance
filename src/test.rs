#![cfg(test)]

use super::*;
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    token, Address, Env,
};

fn setup_swarm(
    env: &Env,
) -> (
    SwarmAllowanceContractClient<'static>,
    Address, // token
    Address, // owner
    Address, // root_agent
    Address, // child_a
    Address, // child_b
    Address, // grandchild_a1
    Address, // destination
) {
    env.mock_all_auths();
    let contract_id = env.register(SwarmAllowanceContract, ());
    let client = SwarmAllowanceContractClient::new(env, &contract_id);

    let token_admin = Address::generate(env);
    let sac = env.register_stellar_asset_contract_v2(token_admin);
    let token_addr = sac.address();

    let owner = Address::generate(env);
    let root_agent = Address::generate(env);
    let child_a = Address::generate(env);
    let child_b = Address::generate(env);
    let grandchild_a1 = Address::generate(env);
    let destination = Address::generate(env);

    token::StellarAssetClient::new(env, &token_addr).mint(&owner, &1_000_000_000);
    token::Client::new(env, &token_addr).approve(&owner, &contract_id, &1_000_000_000, &100_000);

    (
        client,
        token_addr,
        owner,
        root_agent,
        child_a,
        child_b,
        grandchild_a1,
        destination,
    )
}

#[test]
fn test_multi_tier_delegation_and_real_sac_spend() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, grandchild_a1, dest) =
        setup_swarm(&env);
    let token_client = token::Client::new(&env, &token_addr);

    // Owner delegates 100 XLM to Root Agent (Tier 0)
    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &10_000);

    // Root splits 40 XLM to Child A and 30 XLM to Child B (Tier 1)
    client.delegate_sub_agent(&root, &child_a, &400_000_000, &8_000);
    client.delegate_sub_agent(&root, &child_b, &300_000_000, &8_000);

    // Child A delegates 15 XLM to Grandchild A1 (Tier 2)
    client.delegate_sub_agent(&child_a, &grandchild_a1, &150_000_000, &99_999);

    let gc_node = client.get_node(&grandchild_a1).unwrap();
    assert_eq!(gc_node.depth, 2);
    // Clamped to Child A's expiry (8_000 < 99_999)
    assert_eq!(gc_node.valid_until, 8_000);

    // Grandchild executes real SAC spend of 10 XLM
    client.spend_delegated(&grandchild_a1, &dest, &100_000_000);

    assert_eq!(token_client.balance(&dest), 100_000_000);
    assert_eq!(client.get_node(&root).unwrap().delegated_stroops, 700_000_000);
    assert_eq!(client.get_node(&child_a).unwrap().delegated_stroops, 150_000_000);
    assert_eq!(client.get_node(&grandchild_a1).unwrap().spent_stroops, 100_000_000);
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn test_collective_children_cannot_overallocate_parent() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, _, _) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &100_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &70_000_000, &5_000);
    // Only 30_000_000 remains; requesting 40_000_000 must fail with CapExceeded (#6)
    client.delegate_sub_agent(&root, &child_b, &40_000_000, &5_000);
}

#[test]
#[should_panic(expected = "Error(Contract, #8)")]
fn test_freeze_subtree_immediately_blocks_grandchild() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, _, grandchild_a1, dest) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &400_000_000, &8_000);
    client.delegate_sub_agent(&child_a, &grandchild_a1, &150_000_000, &8_000);

    // Owner freezes Child A
    client.freeze_subtree(&owner, &child_a);

    // Grandchild A1 spend must fail with AncestorFrozenOrExpired (#8)
    client.spend_delegated(&grandchild_a1, &dest, &10_000_000);
}

#[test]
fn test_sibling_branch_unaffected_when_other_branch_frozen() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, _, dest) = setup_swarm(&env);
    let token_client = token::Client::new(&env, &token_addr);

    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &300_000_000, &8_000);
    client.delegate_sub_agent(&root, &child_b, &300_000_000, &8_000);

    client.freeze_subtree(&root, &child_a);

    // Child B can still spend normally
    client.spend_delegated(&child_b, &dest, &50_000_000);
    assert_eq!(token_client.balance(&dest), 50_000_000);
}

#[test]
#[should_panic(expected = "Error(Contract, #10)")]
fn test_parent_expiry_halts_descendant_spend() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, _, _, dest) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &500);
    // Child requests 10_000 expiry, clamped to parent's 500
    client.delegate_sub_agent(&root, &child_a, &200_000_000, &10_000);

    env.ledger().set_timestamp(501);
    client.spend_delegated(&child_a, &dest, &10_000_000);
}

#[test]
fn test_delegation_reaches_max_depth_boundary_and_rejects_overflow_depth() {
    let env = Env::default();
    let (client, token_addr, owner, root, _, _, _, dest) = setup_swarm(&env);
    let token_client = token::Client::new(&env, &token_addr);

    // Depth 0 (root) -> delegate sequentially through depth 7 (MAX_DELEGATION_DEPTH - 1)
    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &10_000);
    let mut parent = root.clone();
    let mut budget = 900_000_000_i128;
    for expected_depth in 1..MAX_DELEGATION_DEPTH {
        let next_child = Address::generate(&env);
        client.delegate_sub_agent(&parent, &next_child, &budget, &9_000);
        let node = client.get_node(&next_child).unwrap();
        assert_eq!(node.depth, expected_depth);
        parent = next_child;
        budget -= 50_000_000;
    }

    // Leaf at depth 7 can spend cleanly
    client.spend_delegated(&parent, &dest, &10_000_000);
    assert_eq!(token_client.balance(&dest), 10_000_000);

    // Attempting depth 8 (== MAX_DELEGATION_DEPTH) must fail with Error::MaxDepthExceeded (#9)
    let too_deep = Address::generate(&env);
    let err = client.try_delegate_sub_agent(&parent, &too_deep, &1_000_000, &9_000);
    assert!(err.is_err());
}

#[test]
fn test_exact_residual_balance_and_integer_overflow_boundaries() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, _, dest) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &100_000_000, &10_000);
    // Spend 30M directly from root, leaving 70M residual
    client.spend_delegated(&root, &dest, &30_000_000);
    // Delegate 45M to child_a, leaving exactly 25M residual
    client.delegate_sub_agent(&root, &child_a, &45_000_000, &8_000);

    // Delegating 25M + 1 fails with CapExceeded (#6)
    let over = Address::generate(&env);
    assert!(client.try_delegate_sub_agent(&root, &over, &25_000_001, &8_000).is_err());

    // Delegating i128::MAX fails cleanly without panicking on arithmetic overflow
    let overflow_child = Address::generate(&env);
    assert!(client.try_delegate_sub_agent(&root, &overflow_child, &i128::MAX, &8_000).is_err());

    // Delegating exact residual 25M to child_b succeeds and exhausts root remaining capacity to 0
    client.delegate_sub_agent(&root, &child_b, &25_000_000, &8_000);
    let extra_child = Address::generate(&env);
    assert!(client.try_delegate_sub_agent(&root, &extra_child, &1, &8_000).is_err());
}

#[test]
fn test_deep_subtree_freeze_blocks_leaf_while_isolating_sibling_branch() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, _, dest) = setup_swarm(&env);
    let token_client = token::Client::new(&env, &token_addr);

    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &400_000_000, &9_000);
    client.delegate_sub_agent(&root, &child_b, &400_000_000, &9_000);

    // Build 4-level chain under child_a
    let mut cur = child_a.clone();
    for _ in 0..3 {
        let next = Address::generate(&env);
        client.delegate_sub_agent(&cur, &next, &100_000_000, &9_000);
        cur = next;
    }

    // Freeze child_a -> deep leaf fails, sibling child_b still spends
    client.freeze_subtree(&owner, &child_a);
    assert!(client.try_spend_delegated(&cur, &dest, &5_000_000).is_err());
    client.spend_delegated(&child_b, &dest, &25_000_000);
    assert_eq!(token_client.balance(&dest), 25_000_000);
}

#[test]
#[should_panic(expected = "Error(Contract, #9)")]
fn test_exceeding_max_delegation_depth_panics_with_code_9() {
    let env = Env::default();
    let (client, token_addr, owner, root, _, _, _, _) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &1_000_000_000, &10_000);
    let mut parent = root;
    for _ in 1..MAX_DELEGATION_DEPTH {
        let child = Address::generate(&env);
        client.delegate_sub_agent(&parent, &child, &10_000_000, &9_000);
        parent = child;
    }
    let overflow_depth_child = Address::generate(&env);
    client.delegate_sub_agent(&parent, &overflow_depth_child, &1_000_000, &9_000);
}
