//! Replay-library property test: random contract operations, XDR event
//! folding through `replay::fold`, and comparison against live storage reads.

#![cfg(test)]
extern crate std;

use std::env as std_env;
use std::format;
use std::string::{String as StdString, ToString};
use std::vec::Vec as StdVec;

use replay::Event as ReplayEvent;
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _};
use soroban_sdk::xdr::{self, ContractEventBody, ScVal};
use soroban_sdk::{
    Address, BytesN, Env, InvokeError, String as SdkString, Symbol, TryFromVal, Vec as SdkVec,
};

use crate::constants::RECOVERY_DELAY_SECONDS;
use crate::errors::ContractError;
use crate::storage;
use crate::types::{PortfolioStatus, PriceTiers};
use crate::{FolderContract, FolderContractClient};

const DEFAULT_SEED: u64 = 0x5EED_0368;
const DEFAULT_STEPS: usize = 64;
const RECORD_KEYS: [&str; 3] = ["kyc", "bio", "site"];

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

fn pick<T: Clone>(rng: &mut Rng, items: &[T]) -> T {
    let idx = rng.below(items.len());
    items.get(idx).expect("pool must be non-empty").clone()
}

fn parse_seed(raw: &str) -> Option<u64> {
    match raw.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => raw.parse::<u64>().ok(),
    }
}

struct Harness<'a> {
    env: &'a Env,
    contract: Address,
    client: FolderContractClient<'a>,
    admin: Address,
    owners: StdVec<Address>,
    guardians: StdVec<Address>,
    payees: StdVec<Address>,
    names: StdVec<SdkString>,
    cids: StdVec<SdkString>,
    uris: StdVec<SdkString>,
    template_ids: [u32; 3],
    step: u32,
    events: StdVec<ReplayEvent>,
    request_ids: StdVec<u32>,
}

impl<'a> Harness<'a> {
    fn new(env: &'a Env) -> Self {
        let contract = env.register(FolderContract, ());
        let client = FolderContractClient::new(env, &contract);
        let admin = Address::generate(env);
        let owners = (0..8).map(|_| Address::generate(env)).collect();
        let guardians = (0..3).map(|_| Address::generate(env)).collect();
        let payees = (0..3).map(|_| Address::generate(env)).collect();
        let names = [
            "alice.folder",
            "bob.folder",
            "carol.folder",
            "dave.folder",
            "erin.folder",
            "frank.folder",
        ]
        .iter()
        .map(|name| SdkString::from_str(env, name))
        .collect();
        let cids = [
            "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
            "bafybeihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
        ]
        .iter()
        .map(|cid| SdkString::from_str(env, cid))
        .collect();
        let uris = [
            "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
            "ipfs://bafybeihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
        ]
        .iter()
        .map(|uri| SdkString::from_str(env, uri))
        .collect();
        Self {
            env,
            contract,
            client,
            admin,
            owners,
            guardians,
            payees,
            names,
            cids,
            uris,
            template_ids: [1, 2, 3],
            step: 0,
            events: StdVec::new(),
            request_ids: StdVec::new(),
        }
    }

    fn owner(&self, idx: usize) -> Address {
        self.owners.get(idx).expect("owner").clone()
    }

    fn guardian(&self, idx: usize) -> Address {
        self.guardians.get(idx).expect("guardian").clone()
    }

    fn payee(&self, idx: usize) -> Address {
        self.payees.get(idx).expect("payee").clone()
    }

    fn name(&self, idx: usize) -> SdkString {
        self.names.get(idx).expect("name").clone()
    }

    fn cid(&self, idx: usize) -> SdkString {
        self.cids.get(idx).expect("cid").clone()
    }

    fn uri(&self, idx: usize) -> SdkString {
        self.uris.get(idx).expect("uri").clone()
    }

    fn call<T, E, F>(&mut self, f: F) -> Option<T>
    where
        F: FnOnce(
            &FolderContractClient<'a>,
        ) -> Result<Result<T, E>, Result<ContractError, InvokeError>>,
    {
        self.step = self.step.saturating_add(1);
        self.env
            .ledger()
            .with_mut(|ledger| ledger.sequence_number = self.step);
        let outcome = f(&self.client);
        match outcome {
            Ok(inner) => {
                let captured = self.env.events().all().filter_by_contract(&self.contract);
                for raw in captured.events() {
                    let event = convert_event(self.env, raw, self.step).unwrap_or_else(|err| {
                        panic!("step {}: event conversion: {}", self.step, err)
                    });
                    self.events.push(event);
                }
                inner.ok()
            }
            Err(_) => None,
        }
    }

    fn check(&self, seed: u64, label: &str) {
        let folded = replay::fold(&self.events);
        let live = live_state(
            self.env,
            &self.contract,
            &self.owners,
            &self.names,
            &self.template_ids,
            &self.request_ids,
        );
        let diffs = replay::diff(&folded, &live);
        if !diffs.is_empty() {
            panic!(
                "seed {} step {} ({}): replay/live mismatch: {:?}",
                seed, self.step, label, diffs
            );
        }
    }

    fn advance_timestamp(&self, seconds: u64) {
        self.env.ledger().with_mut(|ledger| {
            ledger.timestamp = ledger.timestamp.saturating_add(seconds);
        });
    }
}

fn address_string(address: &Address) -> StdString {
    format!("{}", address.to_string())
}

fn sdk_string(value: &SdkString) -> StdString {
    format!("{}", value)
}

fn price_tiers(env: &Env, items: &[(u32, i128)]) -> PriceTiers {
    let mut by_len = SdkVec::new(env);
    for (max_len, amount) in items {
        by_len.push_back((*max_len, *amount));
    }
    PriceTiers { by_len }
}

fn address_vec(env: &Env, addresses: &[Address]) -> SdkVec<Address> {
    let mut values = SdkVec::new(env);
    for address in addresses {
        values.push_back(address.clone());
    }
    values
}

fn convert_event(
    env: &Env,
    raw: &xdr::ContractEvent,
    ledger: u32,
) -> Result<ReplayEvent, StdString> {
    let body = match &raw.body {
        ContractEventBody::V0(body) => body,
    };
    let topic_val = body
        .topics
        .first()
        .ok_or_else(|| "event has no topics".to_string())?;
    let topic = match topic_val {
        ScVal::Symbol(symbol) => symbol
            .0
            .to_utf8_string()
            .map_err(|err| format!("topic symbol: {:?}", err))?,
        other => return Err(format!("unexpected topic type: {:?}", other)),
    };
    let fields: StdVec<&ScVal> = match &body.data {
        ScVal::Vec(Some(values)) => values.0.iter().collect(),
        ScVal::Vec(None) => StdVec::new(),
        other => {
            let mut single = StdVec::new();
            single.push(other);
            single
        }
    };
    let mut data = StdVec::new();
    for (idx, value) in fields.iter().enumerate() {
        data.push(convert_field(env, &topic, idx, value)?);
    }
    Ok(ReplayEvent {
        ledger,
        topic,
        data,
    })
}

fn convert_field(
    env: &Env,
    topic: &str,
    idx: usize,
    value: &ScVal,
) -> Result<StdString, StdString> {
    if topic == "tiers_set" && idx == 1 {
        let tiers = PriceTiers::try_from_val(env, value)
            .map_err(|err| format!("tiers_set tiers conversion: {:?}", err))?;
        let mut parts = StdVec::new();
        for (max_len, amount) in tiers.by_len.iter() {
            parts.push(format!("{}={}", max_len, amount));
        }
        return Ok(parts.join(","));
    }
    if topic == "guard_set" && idx == 1 {
        let addresses = SdkVec::<Address>::try_from_val(env, value)
            .map_err(|err| format!("guard_set guardians conversion: {:?}", err))?;
        let mut parts = StdVec::new();
        for address in addresses.iter() {
            parts.push(address_string(&address));
        }
        return Ok(parts.join(","));
    }
    if (topic == "port_flag" && idx == 4) || (topic == "port_stat" && idx == 2) {
        let status = PortfolioStatus::try_from_val(env, value)
            .map_err(|err| format!("portfolio status conversion: {:?}", err))?;
        return Ok(match status {
            PortfolioStatus::Visible => "Visible",
            PortfolioStatus::Flagged => "Flagged",
            PortfolioStatus::Hidden => "Hidden",
        }
        .to_string());
    }
    scval_field(env, value)
}

fn scval_field(env: &Env, value: &ScVal) -> Result<StdString, StdString> {
    match value {
        ScVal::Bool(flag) => Ok(if *flag {
            "true".to_string()
        } else {
            "false".to_string()
        }),
        ScVal::Void => Ok("none".to_string()),
        ScVal::U32(number) => Ok(number.to_string()),
        ScVal::I32(number) => Ok(number.to_string()),
        ScVal::U64(number) => Ok(number.to_string()),
        ScVal::I64(number) => Ok(number.to_string()),
        ScVal::U128(parts) => {
            let combined = ((parts.hi as u128) << 64) | (parts.lo as u128);
            Ok(combined.to_string())
        }
        ScVal::I128(parts) => {
            let combined = ((parts.hi as i128) << 64) | (parts.lo as i128);
            Ok(combined.to_string())
        }
        ScVal::String(text) => text
            .0
            .to_utf8_string()
            .map_err(|err| format!("string field: {:?}", err)),
        ScVal::Symbol(symbol) => symbol
            .0
            .to_utf8_string()
            .map_err(|err| format!("symbol field: {:?}", err)),
        ScVal::Address(_) => {
            let address = Address::try_from_val(env, value)
                .map_err(|err| format!("address field: {:?}", err))?;
            Ok(address_string(&address))
        }
        other => Err(format!("unsupported event field: {:?}", other)),
    }
}

fn live_state(
    env: &Env,
    contract: &Address,
    owners: &[Address],
    names: &[SdkString],
    template_ids: &[u32],
    request_ids: &[u32],
) -> replay::State {
    env.as_contract(contract, || {
        let mut state = replay::State::new();
        for admin in storage::get_admins(env).iter() {
            state.admins.push(address_string(&admin));
        }
        for name in names {
            let name_string = sdk_string(name);
            if let Some(owner) = storage::get_folder_owner(env, name) {
                state
                    .folder_owner
                    .insert(name_string.clone(), address_string(&owner));
            }
            if let Some(revocation) = storage::get_revocation(env, name) {
                state.revoked_folders.insert(
                    name_string.clone(),
                    format!(
                        "{}|{}",
                        address_string(&revocation.admin),
                        revocation.reason_code
                    ),
                );
            }
            if let Some(expiry) = storage::get_folder_expiry(env, name) {
                state.expiries.insert(name_string.clone(), expiry);
            }
            if let Some(payment) = storage::get_payment_address(env, name) {
                state
                    .payment_addresses
                    .insert(name_string.clone(), address_string(&payment));
            }
            for key in RECORD_KEYS {
                let symbol = Symbol::new(env, key);
                if let Some(value) = storage::get_record(env, name, &symbol) {
                    state
                        .records
                        .insert(format!("{}/{}", name_string, key), sdk_string(&value));
                }
            }
        }
        for owner in owners {
            let owner_string = address_string(owner);
            if let Some(folder) = storage::get_owner_folder(env, owner) {
                state
                    .owner_folder
                    .insert(owner_string.clone(), sdk_string(&folder));
            }
            if let Some(template) = storage::get_user_template(env, owner) {
                state.user_template.insert(owner_string.clone(), template);
            }
            if let Some(portfolio) = storage::load_portfolio(env, owner) {
                state.portfolios.insert(
                    owner_string.clone(),
                    (portfolio.template_id, sdk_string(&portfolio.ipfs_cid)),
                );
            }
            if let Some(config) = storage::get_guardians(env, owner) {
                let mut guardians = StdVec::new();
                for guardian in config.guardians.iter() {
                    guardians.push(address_string(&guardian));
                }
                state
                    .guardians
                    .insert(owner_string.clone(), (guardians, config.threshold));
            }
            if storage::get_claim_commit(env, owner).is_some() {
                state.committed.push(owner_string.clone());
            }
            match storage::get_portfolio_status(env, owner) {
                PortfolioStatus::Visible => {}
                PortfolioStatus::Flagged => {
                    state
                        .portfolio_status
                        .insert(owner_string, "Flagged".to_string());
                }
                PortfolioStatus::Hidden => {
                    state
                        .portfolio_status
                        .insert(owner_string, "Hidden".to_string());
                }
            }
        }
        let mut template_list = StdVec::new();
        for id in storage::get_template_list(env).iter() {
            template_list.push(id);
        }
        for id in template_ids
            .iter()
            .copied()
            .chain(template_list.iter().copied())
        {
            if !template_list.contains(&id) {
                continue;
            }
            if let Some(template) = storage::get_template(env, id) {
                state.templates.insert(
                    id,
                    (
                        sdk_string(&template.metadata_uri),
                        address_string(&template.creator),
                    ),
                );
            }
            let usage = storage::get_template_usage(env, id);
            if usage > 0 {
                state.template_usage.insert(id, usage);
            }
        }
        if let Some(lease) = storage::get_lease_config(env) {
            state.lease = Some((lease.period_secs, lease.grace_secs));
        }
        let tiers = storage::get_price_tiers(env);
        for (max_len, amount) in tiers.by_len.iter() {
            state.tiers.insert(max_len, amount.to_string());
        }
        let interval = storage::get_min_update_interval(env);
        if interval > 0 {
            state.min_update_interval = Some(interval);
        }
        for request_id in request_ids {
            if let Some(request) = storage::get_recovery_request(env, *request_id) {
                state.recoveries.insert(
                    address_string(&request.owner),
                    address_string(&request.new_owner),
                );
            }
        }
        state
    })
}

fn run_scripted(h: &mut Harness<'_>, seed: u64) {
    let env = h.env;
    let admin = h.admin.clone();
    let name_a = h.name(0);
    let name_b = h.name(1);
    let cid_a = h.cid(0);
    let cid_b = h.cid(1);
    let uri_a = h.uri(0);
    let uri_b = h.uri(1);
    let owner_a = h.owner(0);
    let owner_b = h.owner(1);
    let owner_c = h.owner(2);
    let owner_d = h.owner(3);
    let owner_e = h.owner(4);
    let owner_f = h.owner(5);
    let g0 = h.guardian(0);
    let g1 = h.guardian(1);

    h.call(|c| c.try_initialize(&admin)).expect("initialize");
    h.check(seed, "initialize");

    h.call(|c| c.try_register_template(&admin, &1, &uri_a))
        .expect("register template 1");
    h.check(seed, "register template 1");

    h.call(|c| c.try_register_template(&admin, &2, &uri_b))
        .expect("register template 2");
    h.check(seed, "register template 2");

    let extra_admin = Address::generate(env);
    h.call(|c| c.try_add_admin(&admin, &extra_admin))
        .expect("add admin");
    h.check(seed, "add admin");
    h.call(|c| c.try_remove_admin(&admin, &extra_admin))
        .expect("remove admin");
    h.check(seed, "remove admin");

    let token = Address::generate(env);
    let treasury = Address::generate(env);
    h.call(|c| c.try_set_claim_fee(&admin, &token, &0, &treasury))
        .expect("disable claim fee");
    h.check(seed, "disable claim fee");

    let tier_table = price_tiers(env, &[(3, 100), (10, 50)]);
    h.call(|c| c.try_set_price_tiers(&admin, &tier_table))
        .expect("set price tiers");
    h.check(seed, "set price tiers");

    h.call(|c| c.try_set_lease_config(&admin, &180, &30))
        .expect("enable leases");
    h.check(seed, "enable leases");

    h.call(|c| c.try_claim_and_mint(&owner_a, &name_a, &1, &cid_a))
        .expect("claim and mint A");
    h.check(seed, "claim and mint A");

    h.call(|c| c.try_renew_folder(&owner_a, &1))
        .expect("renew A");
    h.check(seed, "renew A");

    h.call(|c| c.try_update_portfolio(&owner_a, &cid_b))
        .expect("update A");
    h.check(seed, "update A");

    h.call(|c| c.try_set_min_update_interval(&admin, &5))
        .expect("set update interval");
    h.check(seed, "set update interval");

    h.advance_timestamp(10);
    h.call(|c| c.try_update_portfolio(&owner_a, &cid_a))
        .expect("update A after interval");
    h.check(seed, "update A after interval");

    let key_kyc = SdkString::from_str(env, "kyc");
    let key_bio = SdkString::from_str(env, "bio");
    let val_verified = SdkString::from_str(env, "verified");
    let val_hello = SdkString::from_str(env, "hello");
    h.call(|c| c.try_set_record(&owner_a, &key_kyc, &val_verified))
        .expect("set record kyc");
    h.check(seed, "set record kyc");
    h.call(|c| c.try_set_record(&owner_a, &key_bio, &val_hello))
        .expect("set record bio");
    h.check(seed, "set record bio");
    h.call(|c| c.try_remove_record(&owner_a, &key_bio))
        .expect("remove record bio");
    h.check(seed, "remove record bio");

    let payee_a = h.payee(0);
    let payee_b = h.payee(1);
    let payee_c = h.payee(2);
    h.call(|c| c.try_set_payment_address(&owner_a, &payee_a))
        .expect("set payment A");
    h.check(seed, "set payment A");
    h.call(|c| c.try_clear_payment_address(&owner_a))
        .expect("clear payment A");
    h.check(seed, "clear payment A");
    h.call(|c| c.try_set_payment_address(&owner_a, &payee_b))
        .expect("reset payment A");
    h.check(seed, "reset payment A");

    let guardians_a = address_vec(env, &[g0.clone(), g1.clone()]);
    h.call(|c| c.try_set_guardians(&owner_a, &guardians_a, &2))
        .expect("set guardians A");
    h.check(seed, "set guardians A");

    let request_a = h
        .call(|c| c.try_initiate_recovery(&g0, &owner_a, &owner_d))
        .expect("initiate recovery A");
    h.request_ids.push(request_a);
    h.check(seed, "initiate recovery A");

    h.call(|c| c.try_approve_recovery(&g1, &request_a))
        .expect("approve recovery A");
    h.check(seed, "approve recovery A");

    h.call(|c| c.try_revoke_folder(&admin, &name_a, &3))
        .expect("revoke A");
    h.check(seed, "revoke A");

    h.call(|c| c.try_set_lease_config(&admin, &0, &0))
        .expect("disable leases");
    h.check(seed, "disable leases");

    h.call(|c| c.try_claim_and_mint(&owner_b, &name_b, &1, &cid_b))
        .expect("claim and mint B");
    h.check(seed, "claim and mint B");

    let key_site = SdkString::from_str(env, "site");
    let val_site = SdkString::from_str(env, "example");
    h.call(|c| c.try_set_record(&owner_b, &key_site, &val_site))
        .expect("set record B");
    h.check(seed, "set record B");
    h.call(|c| c.try_set_payment_address(&owner_b, &payee_c))
        .expect("set payment B");
    h.check(seed, "set payment B");

    let guardians_b = address_vec(env, &[g0.clone()]);
    h.call(|c| c.try_set_guardians(&owner_b, &guardians_b, &1))
        .expect("set guardians B");
    h.check(seed, "set guardians B");

    let request_b = h
        .call(|c| c.try_initiate_recovery(&g0, &owner_b, &owner_c))
        .expect("initiate recovery B");
    h.request_ids.push(request_b);
    h.check(seed, "initiate recovery B");

    h.advance_timestamp(RECOVERY_DELAY_SECONDS);
    h.call(|c| c.try_execute_recovery(&request_b))
        .expect("execute recovery B");
    h.check(seed, "execute recovery B");

    h.call(|c| c.try_set_guardians(&owner_c, &guardians_a, &2))
        .expect("set guardians C");
    h.check(seed, "set guardians C");

    let request_c = h
        .call(|c| c.try_initiate_recovery(&g0, &owner_c, &owner_e))
        .expect("initiate recovery C");
    h.request_ids.push(request_c);
    h.check(seed, "initiate recovery C");
    h.call(|c| c.try_approve_recovery(&g1, &request_c))
        .expect("approve recovery C");
    h.check(seed, "approve recovery C");
    h.call(|c| c.try_cancel_recovery(&g0, &request_c))
        .expect("cancel recovery C");
    h.check(seed, "cancel recovery C");

    h.call(|c| c.try_set_portfolio_flag(&admin, &owner_c, &PortfolioStatus::Hidden, &1))
        .expect("hide C");
    h.check(seed, "hide C");
    h.call(|c| c.try_set_portfolio_flag(&admin, &owner_c, &PortfolioStatus::Visible, &2))
        .expect("show C");
    h.check(seed, "show C");
    h.call(|c| c.try_set_portfolio_flag(&admin, &owner_c, &PortfolioStatus::Flagged, &3))
        .expect("flag C");
    h.check(seed, "flag C");

    let owner_f_name = h.name(4);
    let salt_f = BytesN::from_array(env, &[0x11; 32]);
    let commitment_f = h.client.claim_commitment(&owner_f, &owner_f_name, &salt_f);
    h.call(|c| c.try_commit_claim(&owner_f, &commitment_f))
        .expect("commit F");
    h.check(seed, "commit F");
    h.call(|c| c.try_claim_folder(&owner_f, &owner_f_name))
        .expect("claim F");
    h.check(seed, "claim F");
}

fn run_random(h: &mut Harness<'_>, seed: u64, steps: usize) {
    let env = h.env;
    let mut rng = Rng::new(seed ^ 0xA5A5_0000_0368_3654);
    for step in 0..steps {
        let op = rng.below(22);
        let label = format!("random op {} kind {}", step, op);
        match op {
            0 => {
                let owner = pick(&mut rng, &h.owners);
                let name = pick(&mut rng, &h.names);
                if h.call(|c| c.try_claim_folder(&owner, &name)).is_some() {
                    h.check(seed, &label);
                }
            }
            1 => {
                let owner = pick(&mut rng, &h.owners);
                let name = pick(&mut rng, &h.names);
                let template = h.template_ids[rng.below(h.template_ids.len())];
                let cid = pick(&mut rng, &h.cids);
                if h.call(|c| c.try_claim_and_mint(&owner, &name, &template, &cid))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            2 => {
                let owner = pick(&mut rng, &h.owners);
                let template = h.template_ids[rng.below(h.template_ids.len())];
                let cid = pick(&mut rng, &h.cids);
                if h.call(|c| c.try_mint_portfolio(&owner, &template, &cid))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            3 => {
                let owner = pick(&mut rng, &h.owners);
                let cid = pick(&mut rng, &h.cids);
                if h.call(|c| c.try_update_portfolio(&owner, &cid)).is_some() {
                    h.check(seed, &label);
                }
            }
            4 => {
                let owner = pick(&mut rng, &h.owners);
                let template = h.template_ids[rng.below(h.template_ids.len())];
                if h.call(|c| c.try_set_user_template(&owner, &template))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            5 => {
                let admin = h.admin.clone();
                let uri = pick(&mut rng, &h.uris);
                if h.call(|c| c.try_register_template(&admin, &3, &uri))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            6 => {
                let admin = h.admin.clone();
                let ledgers = [0u32, 1, 5, 20][rng.below(4)];
                if h.call(|c| c.try_set_min_update_interval(&admin, &ledgers))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            7 => {
                let admin = h.admin.clone();
                let tiers = match rng.below(4) {
                    0 => price_tiers(env, &[]),
                    1 => price_tiers(env, &[(3, 0)]),
                    2 => price_tiers(env, &[(3, 10), (10, 5)]),
                    _ => price_tiers(env, &[(3, 100), (8, 50), (20, 0)]),
                };
                if h.call(|c| c.try_set_price_tiers(&admin, &tiers)).is_some() {
                    h.check(seed, &label);
                }
            }
            8 => {
                let admin = h.admin.clone();
                let (period, grace) = match rng.below(3) {
                    0 => (0u32, 0u32),
                    1 => (180, 30),
                    _ => (365, 90),
                };
                if h.call(|c| c.try_set_lease_config(&admin, &period, &grace))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            9 => {
                let owner = pick(&mut rng, &h.owners);
                let periods = 1 + rng.below(2) as u32;
                if h.call(|c| c.try_renew_folder(&owner, &periods)).is_some() {
                    h.check(seed, &label);
                }
            }
            10 => {
                let owner = pick(&mut rng, &h.owners);
                let key = RECORD_KEYS[rng.below(RECORD_KEYS.len())];
                let key = SdkString::from_str(env, key);
                let value = ["alpha", "beta", "gamma", "delta"][rng.below(4)];
                let value = SdkString::from_str(env, value);
                if h.call(|c| c.try_set_record(&owner, &key, &value)).is_some() {
                    h.check(seed, &label);
                }
            }
            11 => {
                let owner = pick(&mut rng, &h.owners);
                let key = RECORD_KEYS[rng.below(RECORD_KEYS.len())];
                let key = SdkString::from_str(env, key);
                if h.call(|c| c.try_remove_record(&owner, &key)).is_some() {
                    h.check(seed, &label);
                }
            }
            12 => {
                let owner = pick(&mut rng, &h.owners);
                let payee = pick(&mut rng, &h.payees);
                if h.call(|c| c.try_set_payment_address(&owner, &payee))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            13 => {
                let owner = pick(&mut rng, &h.owners);
                if h.call(|c| c.try_clear_payment_address(&owner)).is_some() {
                    h.check(seed, &label);
                }
            }
            14 => {
                let owner = pick(&mut rng, &h.owners);
                let g0 = h.guardian(0);
                let g1 = h.guardian(1);
                let g2 = h.guardian(2);
                let (guardians, threshold) = match rng.below(3) {
                    0 => (address_vec(env, &[g0]), 1u32),
                    1 => (address_vec(env, &[g0, g1]), 1 + rng.below(2) as u32),
                    _ => (address_vec(env, &[g0, g1, g2]), 2),
                };
                if h.call(|c| c.try_set_guardians(&owner, &guardians, &threshold))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            15 => {
                let guardian = pick(&mut rng, &h.guardians);
                let owner = pick(&mut rng, &h.owners);
                let new_owner = pick(&mut rng, &h.owners);
                if let Some(request_id) =
                    h.call(|c| c.try_initiate_recovery(&guardian, &owner, &new_owner))
                {
                    h.request_ids.push(request_id);
                    h.check(seed, &label);
                }
            }
            16 => {
                let guardian = pick(&mut rng, &h.guardians);
                let request_id = if h.request_ids.is_empty() {
                    0
                } else {
                    h.request_ids[rng.below(h.request_ids.len())]
                };
                if h.call(|c| c.try_approve_recovery(&guardian, &request_id))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            17 => {
                let caller = if rng.below(2) == 0 {
                    pick(&mut rng, &h.guardians)
                } else {
                    pick(&mut rng, &h.owners)
                };
                let request_id = if h.request_ids.is_empty() {
                    0
                } else {
                    h.request_ids[rng.below(h.request_ids.len())]
                };
                if h.call(|c| c.try_cancel_recovery(&caller, &request_id))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            18 => {
                let request_id = if h.request_ids.is_empty() {
                    0
                } else {
                    h.request_ids[rng.below(h.request_ids.len())]
                };
                h.advance_timestamp(RECOVERY_DELAY_SECONDS);
                if h.call(|c| c.try_execute_recovery(&request_id)).is_some() {
                    h.check(seed, &label);
                }
            }
            19 => {
                let admin = h.admin.clone();
                let owner = pick(&mut rng, &h.owners);
                let status = match rng.below(3) {
                    0 => PortfolioStatus::Visible,
                    1 => PortfolioStatus::Flagged,
                    _ => PortfolioStatus::Hidden,
                };
                let reason = 1 + rng.below(3) as u32;
                if h.call(|c| c.try_set_portfolio_flag(&admin, &owner, &status, &reason))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            20 => {
                let admin = h.admin.clone();
                let name = pick(&mut rng, &h.names);
                let reason = 1 + rng.below(3) as u32;
                if h.call(|c| c.try_revoke_folder(&admin, &name, &reason))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
            _ => {
                let owner = pick(&mut rng, &h.owners);
                let bytes = [0xAB; 32];
                let commitment = BytesN::from_array(env, &bytes);
                if h.call(|c| c.try_commit_claim(&owner, &commitment))
                    .is_some()
                {
                    h.check(seed, &label);
                }
            }
        }
    }
}

fn run_final_commit(h: &mut Harness<'_>, seed: u64) {
    let env = h.env;
    let owner_g = h.owner(6);
    let name_g = h.name(5);
    let salt_g = BytesN::from_array(env, &[0x22; 32]);
    let commitment_g = h.client.claim_commitment(&owner_g, &name_g, &salt_g);
    h.call(|c| c.try_commit_claim(&owner_g, &commitment_g))
        .expect("final commit");
    h.check(seed, "final commit");
}

#[test]
fn replay_matches_contract_state_for_random_operations() {
    let seed = std_env::var("REPLAY_PROP_SEED")
        .ok()
        .and_then(|raw| parse_seed(&raw))
        .unwrap_or(DEFAULT_SEED);
    let steps = std_env::var("REPLAY_PROP_STEPS")
        .ok()
        .and_then(|raw| raw.parse::<usize>().ok())
        .unwrap_or(DEFAULT_STEPS);

    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|ledger| {
        ledger.sequence_number = 1;
        ledger.timestamp = 1_700_000_000;
    });
    let mut harness = Harness::new(&env);
    run_scripted(&mut harness, seed);
    run_random(&mut harness, seed, steps);
    run_final_commit(&mut harness, seed);
}
