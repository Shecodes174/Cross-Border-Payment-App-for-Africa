# Escrow Contract Timing Logic Documentation

## Overview

The escrow contract implements four key timing mechanisms that control escrow lifecycle events. This document analyzes boundary conditions, interactions, and safety properties.

## 1. Timing Mechanisms

### 1.1 Retention Period (`set_retention_period`)
- **Purpose**: When released/cancelled escrow records can be archived via `cleanup_escrow`
- **Default**: 90 days (7,776,000 seconds)
- **Boundary Check**: `now < escrow.updated_at + retention` (uses **<**)
- **Config Change Effect**: **APPLIES TO EXISTING ESCROWS**
- **Safety**: Only allows cleanup of Released/Cancelled escrows

### 1.2 Cancel Hold Period (`set_cancel_hold_period`)
- **Purpose**: Minimum time sender must wait before cancelling an escrow
- **Default**: 24 hours (86,400 seconds)
- **Max Limit**: 7 days (604,800 seconds)
- **Boundary Check**: `timestamp < cancellable_at` (uses **<**)
- **Config Change Effect**: **APPLIES TO EXISTING ESCROWS**
- **Safety**: Prevents sender front-running agent's fiat payout

### 1.3 Release Challenge Period (`set_release_challenge_period`)
- **Purpose**: Delay after `confirm_delivery` during which recipient may dispute before agent can release
- **Default**: 0 seconds (disabled)
- **Max Limit**: 7 days (604,800 seconds)
- **Boundary Check**: `timestamp < confirmed_at + challenge_secs` (uses **<**)
- **Config Change Effect**: **APPLIES TO EXISTING ESCROWS**
- **Safety**: Gives recipient time to dispute if fiat payout never arrived

### 1.4 Escrow Expiry (`expire_escrow`)
- **Purpose**: Automatic refund to sender after fixed expiry (permissionless)
- **Default**: 30 days (2,592,000 seconds) - fixed at creation
- **Boundary Check**: `now <= escrow.expires_at` (uses **<=**)
- **Safety**: Blocks operations after expiry; dispute blocks expiry

## 2. Boundary Analysis Table

| Timer | Operation | Boundary Check | t = deadline - 1 | t = deadline | t = deadline + 1 |
|-------|-----------|----------------|------------------|--------------|------------------|
| Retention | `cleanup_escrow` | `now < updated_at + retention` | ❌ Cannot cleanup | ❌ Cannot cleanup | ✅ Can cleanup |
| Cancel Hold | `cancel_escrow` | `timestamp < cancellable_at` | ❌ Cannot cancel | ✅ Can cancel | ✅ Can cancel |
| Release Challenge | `release_escrow` | `timestamp < confirmed_at + challenge_secs` | ❌ Cannot release | ✅ Can release | ✅ Can release |
| Escrow Expiry | `expire_escrow` | `now <= expires_at` | ❌ Cannot expire | ❌ Cannot expire | ✅ Can expire |
| Expiry Guard | `deposit/release/partial` | `timestamp >= expires_at` | ✅ Can operate | ❌ Cannot operate | ❌ Cannot operate |

**Key Observations**:
1. **Inconsistent boundary handling**: Expiry uses `<=` while others use `<`
2. **Release/Cancel precedence**: Cancel blocked if delivery confirmed, regardless of hold period
3. **Config changes affect existing**: All timing configs apply retroactively

## 3. Safety Properties

### 3.1 Dispute Protection
- ✅ `expire_escrow` blocked while escrow is `UnderDispute` (`EscrowNotPending` error)
- ✅ Dispute resolution (`close_disputed_escrow`) can only be called by dispute contract
- ✅ Dispute records cleaned up with escrow during retention

### 3.2 Cleanup Safety
- ✅ `cleanup_escrow` only works on Released/Cancelled escrows (`NotCleanable` error)
- ✅ Cannot cleanup escrows with unreleased funds (still Pending)
- ✅ Retention period ensures audit trail preservation

### 3.3 Operation Ordering
- ✅ Checks-Effects-Interactions pattern followed
- ✅ State updates before token transfers
- ✅ TTL extensions on read/write operations

## 4. Critical Timing Interactions

### 4.1 Cancel vs Release Challenge
- If delivery confirmed: Cancel blocked entirely (`DeliveryConfirmed` error)
- If not confirmed: Cancel allowed after hold period, regardless of challenge period
- **No direct interaction** - delivery confirmation takes precedence

### 4.2 Expiry vs Dispute
- Expiry blocked if escrow is `UnderDispute` (`EscrowNotPending` error)
- Dispute must be resolved via `close_disputed_escrow` before any cleanup

### 4.3 Multiple Timer Scenarios
Example timeline with all timers set:
```
t=0:     Escrow created
t=30min: Delivery confirmed (challenge period starts)
t=1hr:   Cancel hold period ends
t=1hr30min: Release challenge period ends (agent can release)
t=30d:   Escrow expires (if still pending)
t=30d+90d: Retention period ends (if released/cancelled)
```

## 5. Configuration Change Impact

### 5.1 Affects Existing Escrows
- `cancel_hold_period`: Changes effective cancellation time
- `release_challenge_period`: Changes effective release time after confirmation  
- `retention_period`: Changes when existing escrows can be cleaned up

### 5.2 Does NOT Affect Existing
- Platform fee (`set_fee_bps`): Only affects new escrows
- Escrow expiry: Fixed at creation (30 days)
- KYC requirements: New configs apply to future operations

## 6. Migration Strategy

Since timing configs affect existing escrows, consider:

### 6.1 For Production Deployment
1. **Set conservative defaults** initially
2. **Gradually tighten** based on usage patterns
3. **Monitor edge cases** with the boundary tests provided

### 6.2 For Config Changes
1. **Announce changes** in advance (off-chain)
2. **Consider grandfathering** critical timers for existing escrows
3. **Add migration function** if needed to preserve original timings

### 6.3 Proposed Migration Function
```rust
fn preserve_original_timings(env: &Env, escrow_id: u64) {
    // Store original timings when config changes
    // Use stored values instead of current config
}
```

## 7. Test Coverage Summary

The `timing_tests.rs` file provides comprehensive boundary testing:

### 7.1 Test Categories
1. **Retention period boundaries** (exact, before, after)
2. **Cancel hold period boundaries** with config changes
3. **Release challenge period** with delivery confirmation
4. **Escrow expiry** boundaries and operation blocking
5. **Dispute safety** (expiry blocked while disputed)
6. **Cleanup safety** (pending/unreleased funds protection)
7. **Timer interactions** (multiple timers scenario)

### 7.2 Key Test Assertions
- Config changes apply to existing escrows
- Dispute blocks expiry and cleanup
- Delivery confirmation overrides cancel hold
- Operations blocked at/after expiry
- Cannot cleanup escrows with unreleased funds

## 8. Recommendations

### 8.1 Boundary Consistency
- Consider aligning expiry check to use `>` instead of `>=` for consistency
- Document the inconsistency clearly in contract interface

### 8.2 Production Considerations
1. **Default values** are reasonable for most use cases
2. **Max limits** prevent abusive configurations
3. **Permissionless operations** (expire, cleanup) reduce admin burden

### 8.3 Monitoring
- Track average time to release/cancel/expire
- Monitor dispute frequency during challenge periods
- Alert on config changes affecting large numbers of escrows

## 9. Risk Assessment

### Low Risk
- Retention period cleanup (optional, permissionless)
- Expire escrow (automatic refund, sender-beneficial)

### Medium Risk  
- Cancel hold period changes (affects sender rights)
- Release challenge period changes (affects agent/recipient timing)

### Mitigations
- Admin-only config changes (requires auth)
- Max limits prevent extreme values
- Clear event emissions for audit trail