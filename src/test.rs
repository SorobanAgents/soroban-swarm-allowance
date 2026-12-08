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
fn test_reclaim_unused_sub_allowance_by_parent_restores_capacity() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, _, dest) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &100_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &80_000_000, &8_000);
    client.spend_delegated(&child_a, &dest, &30_000_000);

    // Parent reclaims the unused 50_000_000 stroops from child_a
    let reclaimed = client.reclaim_unused_sub_allowance(&root, &child_a);
    assert_eq!(reclaimed, 50_000_000);

    let root_node = client.get_node(&root).unwrap();
    assert_eq!(root_node.delegated_stroops, 30_000_000);

    let child_node = client.get_node(&child_a).unwrap();
    assert_eq!(child_node.max_stroops, 30_000_000);
    assert!(child_node.frozen);

    // Parent can now delegate the reclaimed capacity to child_b (70_000_000 <= 70_000_000 remaining)
    client.delegate_sub_agent(&root, &child_b, &70_000_000, &8_000);
    assert_eq!(client.get_node(&root).unwrap().delegated_stroops, 100_000_000);

    // Child A cannot double-spend after reclaim
    let res = client.try_spend_delegated(&child_a, &dest, &1);
    assert!(res.is_err());

    // Second reclaim is idempotent and does not double-credit parent
    assert_eq!(client.reclaim_unused_sub_allowance(&root, &child_a), 0);
    assert_eq!(client.get_node(&root).unwrap().delegated_stroops, 100_000_000);
}

#[test]
fn test_reclaim_unused_sub_allowance_by_root_owner_after_expiry() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, _, grandchild_a1, _) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &500_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &200_000_000, &500);
    client.delegate_sub_agent(&child_a, &grandchild_a1, &100_000_000, &500);

    // Advance past child_a expiry: reclaim grandchild first, then child_a for full 200M recovery
    env.ledger().set_timestamp(501);
    let reclaimed_gc = client.reclaim_unused_sub_allowance(&owner, &grandchild_a1);
    assert_eq!(reclaimed_gc, 100_000_000);
    let reclaimed = client.reclaim_unused_sub_allowance(&owner, &child_a);
    assert_eq!(reclaimed, 200_000_000);
    assert_eq!(client.get_node(&root).unwrap().delegated_stroops, 0);
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn test_reclaim_blocked_while_active_child_has_sub_delegations() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, _, grandchild_a1, _) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &500_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &200_000_000, &8_000);
    client.delegate_sub_agent(&child_a, &grandchild_a1, &100_000_000, &8_000);

    client.reclaim_unused_sub_allowance(&root, &child_a);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")]
fn test_reclaim_rejects_unauthorized_caller() {
    let env = Env::default();
    let (client, token_addr, owner, root, child_a, child_b, _, _) = setup_swarm(&env);

    client.create_root_vault(&owner, &root, &token_addr, &500_000_000, &10_000);
    client.delegate_sub_agent(&root, &child_a, &200_000_000, &8_000);

    // Sibling child_b is neither root_owner nor direct parent
    client.reclaim_unused_sub_allowance(&child_b, &child_a);
}
