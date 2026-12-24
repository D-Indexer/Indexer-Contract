use soroban_sdk::testutils::storage::Instance as _;
use soroban_sdk::testutils::Address as _;
use soroban_sdk::xdr::ToXdr;
use soroban_sdk::{Address, Env, String, Vec};

use super::{TestEnv, VALID_CIDV1_RAW};
use crate::constants::{
    MAX_CAPPED_READ_BYTES_DELTA, MAX_INSTANCE_SIZE_BYTES, MAX_PENDING_ADMIN_CHANGES,
    MAX_PENDING_TEMPLATE_SUBMISSIONS, MAX_PRICE_TIERS,
};
use crate::storage;
use crate::types::{AdminChange, AdminOp, DataKey, PortfolioNFT, PriceTiers};

fn legacy_admin_changes(env: &Env, count: u32) -> Vec<(u32, AdminChange)> {
    let mut out = Vec::new(env);
    for i in 0..count {
        out.push_back((
            i,
            AdminChange {
                op: AdminOp::Add,
                target: Address::generate(env),
                eta_ledger: 100 + i,
                eta_ts: 0,
            },
        ));
    }
    out
}

fn capped_tiers(env: &Env) -> PriceTiers {
    let mut by_len = Vec::new(env);
    for i in 0..MAX_PRICE_TIERS {
        by_len.push_back((i + 1, (i + 1) as i128 * 100));
    }
    PriceTiers { by_len }
}

fn capped_submissions(env: &Env) -> Vec<u32> {
    let mut out = Vec::new(env);
    for i in 0..MAX_PENDING_TEMPLATE_SUBMISSIONS {
        out.push_back(1000 + i);
    }
    out
}

#[test]
fn storage_budget_migration_moves_large_collections_to_persistent() {
    let t = TestEnv::new();
    let pending_admins = legacy_admin_changes(&t.env, MAX_PENDING_ADMIN_CHANGES);
    let pending_submissions = capped_submissions(&t.env);
    let tiers = capped_tiers(&t.env);

    t.env.as_contract(&t.contract_id, || {
        t.env
            .storage()
            .instance()
            .set(&DataKey::PendingAdminChanges, &pending_admins);
        t.env
            .storage()
            .instance()
            .set(&DataKey::PendingTemplateSubmissions, &pending_submissions);
        t.env
            .storage()
            .instance()
            .set(&DataKey::PriceTiers, &tiers);
        storage::set_storage_version(&t.env, 0);
    });

    let client = t.client();
    assert_eq!(client.get_storage_version(), 0);
    client.migrate(&t.admin).unwrap();
    assert_eq!(client.get_storage_version(), storage::CURRENT_STORAGE_VERSION);

    t.env.as_contract(&t.contract_id, || {
        assert!(t
            .env
            .storage()
            .persistent()
            .has(&DataKey::PendingAdminChanges));
        assert!(t
            .env
            .storage()
            .persistent()
            .has(&DataKey::PendingTemplateSubmissions));
        assert!(t.env.storage().persistent().has(&DataKey::PriceTiers));
        assert!(!t
            .env
            .storage()
            .instance()
            .has(&DataKey::PendingAdminChanges));
        assert!(!t
            .env
            .storage()
            .instance()
            .has(&DataKey::PendingTemplateSubmissions));
        assert!(!t.env.storage().instance().has(&DataKey::PriceTiers));
        assert_eq!(
            storage::get_pending_admin_changes(&t.env),
            pending_admins
        );
        assert_eq!(
            storage::get_pending_template_submissions(&t.env),
            pending_submissions
        );
        assert_eq!(storage::get_price_tiers(&t.env), tiers);
    });

    // Idempotent once the schema version is current.
    client.migrate(&t.admin).unwrap();
    assert_eq!(client.get_storage_version(), storage::CURRENT_STORAGE_VERSION);
    t.env.as_contract(&t.contract_id, || {
        assert_eq!(
            storage::get_pending_admin_changes(&t.env),
            pending_admins
        );
        assert_eq!(storage::get_price_tiers(&t.env), tiers);
    });
}

fn measure_update_portfolio(capped: bool) -> (u32, i64, u32) {
    let t = TestEnv::new();
    let owner = Address::generate(&t.env);
    let cid = String::from_str(&t.env, VALID_CIDV1_RAW);
    t.env.ledger().with_mut(|l| l.timestamp = 1_000_000_000);

    t.env.as_contract(&t.contract_id, || {
        if capped {
            storage::save_pending_admin_changes(
                &t.env,
                &legacy_admin_changes(&t.env, MAX_PENDING_ADMIN_CHANGES),
            );
            storage::save_pending_template_submissions(&t.env, &capped_submissions(&t.env));
            storage::set_price_tiers(&t.env, &capped_tiers(&t.env));
        }
        storage::save_portfolio(
            &t.env,
            &PortfolioNFT {
                owner: owner.clone(),
                template_id: 1,
                ipfs_cid: cid.clone(),
                minted_at: 0,
            },
        );
    });

    let instance_bytes = t.env.as_contract(&t.contract_id, || {
        t.env.storage().instance().all().to_xdr(&t.env).len() as u32
    });
    assert!(
        instance_bytes <= MAX_INSTANCE_SIZE_BYTES,
        "instance storage is {instance_bytes} bytes, budget is {MAX_INSTANCE_SIZE_BYTES}"
    );

    let client = t.client();
    client.update_portfolio(&owner, &cid).unwrap();
    let res = t.env.cost_estimate().resources();
    (
        instance_bytes,
        res.instructions,
        res.disk_read_bytes,
    )
}

#[test]
fn storage_budget_reports_caps_and_enforces_limits() {
    let (base_instance, base_cpu, base_read) = measure_update_portfolio(false);
    let (capped_instance, capped_cpu, capped_read) = measure_update_portfolio(true);

    let cpu_delta = capped_cpu - base_cpu;
    let read_delta = capped_read as i64 - base_read as i64;

    std::println!(
        "STORAGE_BUDGET instance_bytes(base={base_instance}, capped={capped_instance}, budget={MAX_INSTANCE_SIZE_BYTES}) \
         update_portfolio cpu_insns(base={base_cpu}, capped={capped_cpu}, delta={cpu_delta}) \
         disk_read_bytes(base={base_read}, capped={capped_read}, delta={read_delta})"
    );

    assert!(capped_instance <= MAX_INSTANCE_SIZE_BYTES);
    assert!(capped_instance <= base_instance + 256);
    assert!(
        read_delta <= MAX_CAPPED_READ_BYTES_DELTA,
        "capped collections increased update_portfolio read bytes by {read_delta} (budget {MAX_CAPPED_READ_BYTES_DELTA})"
    );
}
