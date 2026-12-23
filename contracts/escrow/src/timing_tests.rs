#![cfg(test)]
extern crate std;

use soroban_sdk::{
    testutils::{Address as _, Ledger},
    token::{Client as TokenClient, StellarAssetClient},
    Address, Env,
};

use crate::{EscrowContract, EscrowContractClient, EscrowStatus};

fn setup() -> (Env, EscrowContractClient<'static>, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(EscrowContract, ());
    let client = EscrowContractClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let usdc_id = env.register_stellar_asset_contract(admin.clone());
    client.initialize(&admin, &usdc_id);
    (env, client, admin, usdc_id)
}

fn mint_usdc(env: &Env, usdc_id: &Address, admin: &Address, to: &Address, amount: i128) {
    StellarAssetClient::new(env, usdc_id).mint(to, &amount);
}

fn create_escrow_with_sender_funds(
    env: &Env,
    client: &EscrowContractClient,
    admin: &Address,
    usdc_id: &Address,
    amount: i128,
) -> (u64, Address) {
    let sender = Address::generate(env);
    let recipient = Address::generate(env);
    let agent = Address::generate(env);
    mint_usdc(env, usdc_id, admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    (escrow_id, sender)
}

// ─────────────────────────────────────────────────────────────────────────────
// 1. RETENTION PERIOD BOUNDARY TESTS
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_retention_period_boundary_exact() {
    let (env, client, admin, usdc_id) = setup();
    let (escrow_id, sender) = create_escrow_with_sender_funds(&env, &client, &admin, &usdc_id, 1_000_0000000);
    
    // Cancel escrow after hold period
    env.ledger().with_mut(|li| li.timestamp += 24 * 60 * 60); // default hold period
    client.cancel_escrow(&sender, &escrow_id);
    
    let updated_at = client.get_escrow(&escrow_id).updated_at;
    let retention = 90 * 24 * 60 * 60; // default retention period
    
    // Test at exactly retention period boundary
    env.ledger().with_mut(|li| li.timestamp = updated_at + retention - 1);
    assert!(client.try_cleanup_escrow(&escrow_id).is_err(), "Should fail: retention - 1");
    
    env.ledger().with_mut(|li| li.timestamp = updated_at + retention);
    assert!(client.try_cleanup_escrow(&escrow_id).is_err(), "Should fail: exact retention (uses < comparison)");
    
    env.ledger().with_mut(|li| li.timestamp = updated_at + retention + 1);
    client.cleanup_escrow(&escrow_id);
    assert!(client.try_get_escrow(&escrow_id).is_err(), "Should succeed: retention + 1");
}

#[test]
fn test_retention_config_change_applies_to_existing() {
    let (env, client, admin, usdc_id) = setup();
    let (escrow_id, sender) = create_escrow_with_sender_funds(&env, &client, &admin, &usdc_id, 1_000_0000000);
    
    // Cancel escrow
    env.ledger().with_mut(|li| li.timestamp += 24 * 60 * 60);
    client.cancel_escrow(&sender, &escrow_id);
    
    let updated_at = client.get_escrow(&escrow_id).updated_at;
    
    // Change retention to 1 day (86,400 seconds)
    client.set_retention_period(&admin, &86400);
    
    // Wait just over 1 day
    env.ledger().with_mut(|li| li.timestamp = updated_at + 86401);
    client.cleanup_escrow(&escrow_id);
    assert!(client.try_get_escrow(&escrow_id).is_err(), "Config change should apply to existing escrow");
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. CANCEL HOLD PERIOD BOUNDARY TESTS
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_cancel_hold_period_boundary_exact() {
    let (env, client, admin, usdc_id) = setup();
    let (escrow_id, sender) = create_escrow_with_sender_funds(&env, &client, &admin, &usdc_id, 1_000_0000000);
    
    let created_at = client.get_escrow(&escrow_id).created_at;
    let hold_period = client.get_cancel_hold_period(); // default 24 hours
    
    // Test at hold period - 1 second
    env.ledger().with_mut(|li| li.timestamp = created_at + hold_period - 1);
    assert!(client.try_cancel_escrow(&sender, &escrow_id).is_err(), "Should fail: hold period - 1");
    
    // Test at exact hold period (uses >= comparison)
    env.ledger().with_mut(|li| li.timestamp = created_at + hold_period);
    client.cancel_escrow(&sender, &escrow_id);
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Cancelled);
}

#[test]
fn test_cancel_hold_config_change_applies_to_existing() {
    let (env, client, admin, usdc_id) = setup();
    let (escrow_id, sender) = create_escrow_with_sender_funds(&env, &client, &admin, &usdc_id, 1_000_0000000);
    
    let created_at = client.get_escrow(&escrow_id).created_at;
    
    // Change hold period to 1 hour
    client.set_cancel_hold_period(&admin, &3600);
    
    // Wait 1 hour + 1 second
    env.ledger().with_mut(|li| li.timestamp = created_at + 3601);
    client.cancel_escrow(&sender, &escrow_id);
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Cancelled);
}

#[test]
fn test_cancel_hold_period_with_confirmed_delivery() {
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Agent confirms delivery BEFORE hold period ends
    env.ledger().with_mut(|li| li.timestamp += 60); // 1 minute after creation
    client.confirm_delivery(&agent, &escrow_id);
    
    // Wait past hold period
    env.ledger().with_mut(|li| li.timestamp += 24 * 60 * 60);
    assert!(client.try_cancel_escrow(&sender, &escrow_id).is_err(), "Cancel should be blocked by confirmed delivery");
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. RELEASE CHALLENGE PERIOD BOUNDARY TESTS
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_release_challenge_period_boundary_exact() {
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Set challenge period to 1 hour
    client.set_release_challenge_period(&admin, &3600);
    
    // Confirm delivery
    client.confirm_delivery(&agent, &escrow_id);
    let confirmed_at = env.ledger().timestamp();
    
    // Test at challenge period - 1 second
    env.ledger().with_mut(|li| li.timestamp = confirmed_at + 3600 - 1);
    assert!(client.try_release_escrow(&agent, &escrow_id).is_err(), "Should fail: challenge period - 1");
    
    // Test at exact challenge period (uses >= comparison)
    env.ledger().with_mut(|li| li.timestamp = confirmed_at + 3600);
    client.release_escrow(&agent, &escrow_id);
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Released);
}

#[test]
fn test_release_challenge_config_change_applies_to_existing() {
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Confirm delivery
    client.confirm_delivery(&agent, &escrow_id);
    let confirmed_at = env.ledger().timestamp();
    
    // Change challenge period to 30 minutes AFTER confirmation
    client.set_release_challenge_period(&admin, &1800);
    
    // Wait 30 minutes + 1 second
    env.ledger().with_mut(|li| li.timestamp = confirmed_at + 1801);
    client.release_escrow(&agent, &escrow_id);
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Released);
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. ESCROW EXPIRY BOUNDARY TESTS
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_escrow_expiry_boundary_exact() {
    let (env, client, admin, usdc_id) = setup();
    let (escrow_id, sender) = create_escrow_with_sender_funds(&env, &client, &admin, &usdc_id, 1_000_0000000);
    
    let created_at = client.get_escrow(&escrow_id).created_at;
    let expiry = 30 * 24 * 60 * 60; // DEFAULT_EXPIRY_SECS
    
    // Test at expiry - 1 second
    env.ledger().with_mut(|li| li.timestamp = created_at + expiry - 1);
    assert!(client.try_expire_escrow(&escrow_id).is_err(), "Should fail: expiry - 1");
    
    // Test at exact expiry (uses > comparison, not >=)
    env.ledger().with_mut(|li| li.timestamp = created_at + expiry);
    assert!(client.try_expire_escrow(&escrow_id).is_err(), "Should fail: exact expiry");
    
    // Test at expiry + 1 second
    env.ledger().with_mut(|li| li.timestamp = created_at + expiry + 1);
    client.expire_escrow(&escrow_id);
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Cancelled);
}

#[test]
fn test_expire_escrow_dispute_blocked() {
    let (env, escrow, _escrow_contract_id, _dispute_resolution_id, admin, usdc_id, _) = {
        use dispute_resolution_contract::{DisputeResolutionContract, DisputeResolutionContractClient};
        
        let env = Env::default();
        env.mock_all_auths();
        
        let escrow_contract_id = env.register(EscrowContract, ());
        let escrow_client = EscrowContractClient::new(&env, &escrow_contract_id);
        
        let dispute_resolution_id = env.register(DisputeResolutionContract, ());
        let dispute_client = DisputeResolutionContractClient::new(&env, &dispute_resolution_id);
        
        let admin = Address::generate(&env);
        let usdc_id = env.register_stellar_asset_contract(admin.clone());
        let arbitrator = Address::generate(&env);
        
        escrow_client.initialize(&admin, &usdc_id);
        escrow_client.set_dispute_contract(&admin, &dispute_resolution_id);
        
        dispute_client.initialize(&admin, &arbitrator, &usdc_id, &256u32, &admin);
        dispute_client.set_escrow_contract(&admin, &escrow_contract_id);
        
        (env, escrow_client, escrow_contract_id, dispute_resolution_id, admin, usdc_id, arbitrator)
    };
    
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = escrow.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Open a dispute
    let _dispute_id = escrow.dispute_escrow(&sender, &escrow_id);
    assert_eq!(escrow.get_escrow(&escrow_id).status, EscrowStatus::UnderDispute);
    
    // Try to expire while dispute is open
    let created_at = escrow.get_escrow(&escrow_id).created_at;
    env.ledger().with_mut(|li| li.timestamp = created_at + 30 * 24 * 60 * 60 + 1);
    assert!(escrow.try_expire_escrow(&escrow_id).is_err(), "Expire should fail while dispute is open");
}

#[test]
fn test_operations_blocked_after_expiry() {
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount * 2);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    let created_at = client.get_escrow(&escrow_id).created_at;
    let expiry = 30 * 24 * 60 * 60;
    
    // Test at exact expiry boundary for various operations
    env.ledger().with_mut(|li| li.timestamp = created_at + expiry);
    
    // deposit() should fail at exact expiry (>= comparison)
    assert!(client.try_deposit(&sender, &escrow_id, &amount).is_err(), "Deposit should fail at exact expiry");
    
    // release_escrow() should fail at exact expiry
    client.confirm_delivery(&agent, &escrow_id);
    assert!(client.try_release_escrow(&agent, &escrow_id).is_err(), "Release should fail at exact expiry");
    
    // partial_release() should fail at exact expiry
    assert!(client.try_partial_release(&agent, &escrow_id, &500_000000).is_err(), "Partial release should fail at exact expiry");
}

// ─────────────────────────────────────────────────────────────────────────────
// 5. CLEANUP ESCROW SAFETY TESTS
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_cleanup_escrow_pending_blocked() {
    let (env, client, admin, usdc_id) = setup();
    let (escrow_id, _) = create_escrow_with_sender_funds(&env, &client, &admin, &usdc_id, 1_000_0000000);
    
    // Try to cleanup pending escrow (should fail)
    assert!(client.try_cleanup_escrow(&escrow_id).is_err(), "Cleanup should fail for pending escrow");
}

#[test]
fn test_cleanup_escrow_unreleased_funds_blocked() {
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Partial release leaves funds
    client.partial_release(&agent, &escrow_id, &500_000000);
    
    // Escrow is still PENDING with remaining funds
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Pending);
    assert_eq!(client.get_escrow(&escrow_id).amount, 500_000000);
    
    // Try to cleanup (should fail)
    assert!(client.try_cleanup_escrow(&escrow_id).is_err(), "Cleanup should fail for escrow with unreleased funds");
}

#[test]
fn test_cleanup_escrow_dispute_winner_record_preserved() {
    use dispute_resolution_contract::{DisputeResolutionContract, DisputeResolutionContractClient};
    
    let env = Env::default();
    env.mock_all_auths();
    
    let escrow_contract_id = env.register(EscrowContract, ());
    let escrow = EscrowContractClient::new(&env, &escrow_contract_id);
    
    let dispute_resolution_id = env.register(DisputeResolutionContract, ());
    let dispute = DisputeResolutionContractClient::new(&env, &dispute_resolution_id);
    
    let admin = Address::generate(&env);
    let usdc_id = env.register_stellar_asset_contract(admin.clone());
    let arbitrator = Address::generate(&env);
    
    escrow.initialize(&admin, &usdc_id);
    escrow.set_dispute_contract(&admin, &dispute_resolution_id);
    
    dispute.initialize(&admin, &arbitrator, &usdc_id, &256u32, &admin);
    dispute.set_escrow_contract(&admin, &escrow_contract_id);
    
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = escrow.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Open and resolve dispute
    let dispute_id = escrow.dispute_escrow(&sender, &escrow_id);
    dispute.resolve_dispute(&arbitrator, &dispute_id, &false); // sender wins
    env.ledger().with_mut(|li| li.timestamp += 24 * 60 * 60 + 1);
    dispute.finalize_resolution(&dispute_id);
    
    assert_eq!(escrow.get_escrow(&escrow_id).status, EscrowStatus::Cancelled);
    assert_eq!(escrow.get_escrow_dispute_winner(&escrow_id), Some(sender.clone()));
    
    // Wait retention period
    let updated_at = escrow.get_escrow(&escrow_id).updated_at;
    env.ledger().with_mut(|li| li.timestamp = updated_at + 90 * 24 * 60 * 60 + 1);
    
    // Cleanup should remove all dispute records
    escrow.cleanup_escrow(&escrow_id);
    assert!(escrow.get_escrow_dispute(&escrow_id).is_none());
    assert!(escrow.get_escrow_dispute_winner(&escrow_id).is_none());
}

// ─────────────────────────────────────────────────────────────────────────────
// 6. TIMING INTERACTION TESTS
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_cancel_during_release_challenge_period_blocked_by_confirmation() {
    // Even if within cancel hold period, delivery confirmation blocks cancel
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    // Set challenge period
    client.set_release_challenge_period(&admin, &3600);
    
    // Confirm delivery immediately (before hold period ends)
    client.confirm_delivery(&agent, &escrow_id);
    
    // Wait past hold period
    env.ledger().with_mut(|li| li.timestamp += 24 * 60 * 60);
    
    // Cancel should fail (delivery confirmed takes precedence)
    assert!(client.try_cancel_escrow(&sender, &escrow_id).is_err(), "Cancel blocked by confirmed delivery");
}

#[test]
fn test_multiple_timers_interaction() {
    let (env, client, admin, usdc_id) = setup();
    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let agent = Address::generate(&env);
    let amount = 1_000_0000000i128;
    
    mint_usdc(&env, &usdc_id, &admin, &sender, amount);
    let escrow_id = client.create_escrow(&sender, &recipient, &agent, &amount, &250);
    
    let created_at = client.get_escrow(&escrow_id).created_at;
    
    // Set all timers
    client.set_cancel_hold_period(&admin, &3600); // 1 hour
    client.set_release_challenge_period(&admin, &1800); // 30 minutes
    client.set_retention_period(&admin, &86400); // 1 day
    
    // Timeline:
    // 0: created
    // +30min: confirm delivery
    // +1hr: cancel window opens
    // +1hr30min: release window opens
    
    // Confirm at 30 minutes
    env.ledger().with_mut(|li| li.timestamp = created_at + 1800);
    client.confirm_delivery(&agent, &escrow_id);
    
    // Try cancel at 59 minutes (should fail - before hold period)
    env.ledger().with_mut(|li| li.timestamp = created_at + 3540);
    assert!(client.try_cancel_escrow(&sender, &escrow_id).is_err());
    
    // Try release at 1 hour (should fail - before challenge period ends)
    env.ledger().with_mut(|li| li.timestamp = created_at + 3600);
    assert!(client.try_release_escrow(&agent, &escrow_id).is_err());
    
    // Release at 1 hour 30 minutes (should succeed)
    env.ledger().with_mut(|li| li.timestamp = created_at + 5400);
    client.release_escrow(&agent, &escrow_id);
    assert_eq!(client.get_escrow(&escrow_id).status, EscrowStatus::Released);
}

// Helper functions for test compilation
#[allow(dead_code)]
fn all_events(env: &soroban_sdk::Env) -> soroban_sdk::Vec<(
    soroban_sdk::Address,
    soroban_sdk::Vec<soroban_sdk::Val>,
    soroban_sdk::Val,
)> {
    use soroban_sdk::testutils::Events as _;
    use soroban_sdk::{xdr, Address, TryFromVal, Val, Vec};
    let mut out = Vec::new(env);
    for e in env.events().all().events() {
        let xdr::ContractEventBody::V0(body) = &e.body;
        let Some(contract_id) = e.contract_id.clone() else {
            continue;
        };
        let contract =
            Address::try_from_val(env, &xdr::ScAddress::Contract(contract_id)).unwrap();
        let mut topics: Vec<Val> = Vec::new(env);
        for t in body.topics.iter() {
            topics.push_back(Val::try_from_val(env, t).unwrap());
        }
        out.push_back((contract, topics, Val::try_from_val(env, &body.data).unwrap()));
    }
    out
}