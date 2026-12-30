//! Differential harness for the monolith and the split-contract spike (#366).
//!
//! Both implementations run identical operation sequences against isolated
//! `Env`s. Results, contract error codes and the per-operation event stream
//! (with contract IDs stripped) must match byte for byte.
//!
//! Known intended setup differences: the monolith has one `initialize` which
//! emits `init`; the split initializes the templates and portfolio contracts
//! separately and the registry needs no initialization. Setup events are
//! therefore not compared, and the operation sequence starts from the same
//! empty initialized state on both sides.

use folder_portfolio::{FolderPortfolio, FolderPortfolioClient};
use folder_registry::{FolderRegistry, FolderRegistryClient};
use folder_templates::{FolderTemplates, FolderTemplatesClient};
use indexer_contract::{FolderContract, FolderContractClient};
use soroban_sdk::testutils::{EnvTestConfig, Events};
use soroban_sdk::xdr::{ContractEventBody, ScVal};
use soroban_sdk::{Address, Env, String};

const USER_KEYS: [&str; 6] = [
    "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    "GAAQEAYEAUDAOCAJBIFQYDIOB4IBCEQTCQKRMFYYDENBWHA5DYPSABOV",
    "GAAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQDZ7H",
    "GABAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEJXA",
    "GABQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQHGPC",
    "GACAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAJJHP",
];

const FOLDER_NAMES: [&str; 10] = [
    "alice.folder",
    "bob.folder",
    "carol.folder",
    "dave.folder",
    "alice",
    "ab.folder",
    "Alice.folder",
    "a_b.folder",
    "-bob.folder",
    "bob-.folder",
];

const CIDS: [&str; 6] = [
    "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    "bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia",
    "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
    "short",
    "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzd!",
    "not-a-cid-that-is-long-enough-to-pass-a-length-check-but-invalid",
];

const METADATA_URIS: [&str; 6] = [
    "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    "ipfs://QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG/1.json",
    "https://example.com/template.json",
    "ipfs://short",
    "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi/bad space",
];

const TEMPLATE_IDS: [u32; 6] = [0, 1, 2, 3, 9, 42];

const MAX_OPS: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    ClaimFolder { user: u8, name: u8 },
    RegisterTemplate { admin: u8, template_id: u8, uri: u8 },
    SetUserTemplate { user: u8, template_id: u8 },
    MintPortfolio { user: u8, template_id: u8, cid: u8 },
    UpdatePortfolio { user: u8, cid: u8 },
    GetFolder { name: u8 },
    GetIdentity { user: u8 },
    GetTemplate { template_id: u8 },
    ListTemplates,
    GetPortfolio { user: u8 },
    VerifyPortfolio { user: u8 },
}

pub fn ops_from_bytes(data: &[u8]) -> Vec<Op> {
    let mut ops = Vec::new();
    for chunk in data.chunks_exact(4).take(MAX_OPS) {
        let kind = chunk[0] % 11;
        let a = chunk[1];
        let b = chunk[2];
        let c = chunk[3];
        let op = match kind {
            0 => Op::ClaimFolder { user: a, name: b },
            1 => Op::RegisterTemplate {
                admin: a,
                template_id: b,
                uri: c,
            },
            2 => Op::SetUserTemplate {
                user: a,
                template_id: b,
            },
            3 => Op::MintPortfolio {
                user: a,
                template_id: b,
                cid: c,
            },
            4 => Op::UpdatePortfolio { user: a, cid: b },
            5 => Op::GetFolder { name: a },
            6 => Op::GetIdentity { user: a },
            7 => Op::GetTemplate { template_id: a },
            8 => Op::ListTemplates,
            9 => Op::GetPortfolio { user: a },
            _ => Op::VerifyPortfolio { user: a },
        };
        ops.push(op);
    }
    ops
}

pub fn data_for_seed(seed: u64, steps: usize) -> Vec<u8> {
    let mut state = seed;
    let mut data = Vec::with_capacity(steps * 4);
    for _ in 0..steps {
        let word = splitmix64(&mut state);
        data.extend_from_slice(&word.to_le_bytes());
    }
    data
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn make_address(env: &Env, key: &str) -> Address {
    Address::from_string(&String::from_str(env, key))
}

fn make_strings(env: &Env, values: &[&str]) -> Vec<String> {
    values.iter().map(|v| String::from_str(env, v)).collect()
}

fn template_id(selector: u8) -> u32 {
    TEMPLATE_IDS[selector as usize % TEMPLATE_IDS.len()]
}

struct Common {
    env: Env,
    admin: Address,
    users: Vec<Address>,
    names: Vec<String>,
    cids: Vec<String>,
    uris: Vec<String>,
}

impl Common {
    fn new() -> Self {
        let mut env = Env::default();
        env.set_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        env.mock_all_auths();
        let users: Vec<Address> = USER_KEYS
            .iter()
            .map(|key| make_address(&env, key))
            .collect();
        let admin = users[0].clone();
        let names = make_strings(&env, &FOLDER_NAMES);
        let cids = make_strings(&env, &CIDS);
        let uris = make_strings(&env, &METADATA_URIS);
        Self {
            env,
            admin,
            users,
            names,
            cids,
            uris,
        }
    }

    fn user(&self, selector: u8) -> Address {
        self.users[selector as usize % self.users.len()].clone()
    }

    fn name(&self, selector: u8) -> String {
        self.names[selector as usize % self.names.len()].clone()
    }

    fn cid(&self, selector: u8) -> String {
        self.cids[selector as usize % self.cids.len()].clone()
    }

    fn uri(&self, selector: u8) -> String {
        self.uris[selector as usize % self.uris.len()].clone()
    }
}

struct Mono {
    common: Common,
    client: FolderContractClient<'static>,
}

struct Split {
    common: Common,
    registry: FolderRegistryClient<'static>,
    templates: FolderTemplatesClient<'static>,
    portfolio: FolderPortfolioClient<'static>,
}

fn new_mono() -> Mono {
    let common = Common::new();
    let contract = common.env.register(FolderContract, ());
    let client = FolderContractClient::new(&common.env, &contract);
    client.initialize(&common.admin);
    Mono { common, client }
}

fn new_split() -> Split {
    let common = Common::new();
    let registry_id = common.env.register(FolderRegistry, ());
    let templates_id = common.env.register(FolderTemplates, ());
    let portfolio_id = common.env.register(FolderPortfolio, ());
    let templates = FolderTemplatesClient::new(&common.env, &templates_id);
    templates.initialize(&common.admin);
    let portfolio = FolderPortfolioClient::new(&common.env, &portfolio_id);
    portfolio.initialize(&common.admin, &registry_id, &templates_id);
    let registry = FolderRegistryClient::new(&common.env, &registry_id);
    Split {
        common,
        registry,
        templates,
        portfolio,
    }
}

fn sid(value: &String) -> std::string::String {
    let bytes = value.to_bytes();
    std::string::String::from_utf8(bytes.iter().collect())
        .unwrap_or_else(|_| "<non-utf8>".to_string())
}

fn addr(value: &Address) -> std::string::String {
    format!("{value:?}")
}

fn template_repr(id: u32, uri: &String, creator: &Address) -> std::string::String {
    format!("template({id},{},{})", sid(uri), addr(creator))
}

fn portfolio_repr(owner: &Address, id: u32, cid: &String, minted_at: u64) -> std::string::String {
    format!(
        "portfolio({},{},{},{})",
        addr(owner),
        id,
        sid(cid),
        minted_at
    )
}

fn list_repr(ids: &soroban_sdk::Vec<u32>) -> std::string::String {
    let parts: Vec<std::string::String> = ids.iter().map(|id| id.to_string()).collect();
    format!("[{}]", parts.join(","))
}

macro_rules! code {
    ($e:expr) => {
        format!("code={}", $e as u32)
    };
}

macro_rules! outcome {
    ($res:expr, |$v:ident| $ok:expr, |$e:ident| $bad:expr) => {
        match $res {
            Ok(Ok($v)) => Ok($ok),
            Ok(Err(e)) => Err(format!("return-conversion:{e:?}")),
            Err(Ok($e)) => Err($bad),
            Err(Err(e)) => Err(format!("invoke-error:{e:?}")),
        }
    };
}

fn explain_value(value: &ScVal) -> std::string::String {
    format!("{value:?}")
}

fn events_of_last_invocation(env: &Env) -> Vec<std::string::String> {
    let all = env.events().all();
    let mut out = Vec::new();
    for event in all.events().iter() {
        let ContractEventBody::V0(body) = &event.body;
        let topics: Vec<std::string::String> = body.topics.iter().map(explain_value).collect();
        out.push(format!(
            "type={:?}|topics=[{}]|data={}",
            event.type_,
            topics.join(","),
            explain_value(&body.data)
        ));
    }
    out
}

#[allow(clippy::too_many_lines)]
fn check_step(mono: &Mono, split: &Split, index: usize, op: Op) -> Result<(), std::string::String> {
    let (mono_result, split_result): (
        Result<std::string::String, std::string::String>,
        Result<std::string::String, std::string::String>,
    ) = match op {
        Op::ClaimFolder { user, name } => {
            let m_user = mono.common.user(user);
            let m_name = mono.common.name(name);
            let m = outcome!(
                mono.client.try_claim_folder(&m_user, &m_name),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s_name = split.common.name(name);
            let s = outcome!(
                split.registry.try_claim_folder(&s_user, &s_name),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            (m, s)
        }
        Op::RegisterTemplate {
            admin,
            template_id: tid,
            uri,
        } => {
            let id = template_id(tid);
            let m_admin = mono.common.user(admin);
            let m_uri = mono.common.uri(uri);
            let m = outcome!(
                mono.client.try_register_template(&m_admin, &id, &m_uri),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            let s_admin = split.common.user(admin);
            let s_uri = split.common.uri(uri);
            let s = outcome!(
                split.templates.try_register_template(&s_admin, &id, &s_uri),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            (m, s)
        }
        Op::SetUserTemplate {
            user,
            template_id: tid,
        } => {
            let id = template_id(tid);
            let m_user = mono.common.user(user);
            let m = outcome!(
                mono.client.try_set_user_template(&m_user, &id),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s = outcome!(
                split.portfolio.try_set_user_template(&s_user, &id),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            (m, s)
        }
        Op::MintPortfolio {
            user,
            template_id: tid,
            cid,
        } => {
            let id = template_id(tid);
            let m_user = mono.common.user(user);
            let m_cid = mono.common.cid(cid);
            let m = outcome!(
                mono.client.try_mint_portfolio(&m_user, &id, &m_cid),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s_cid = split.common.cid(cid);
            let s = outcome!(
                split.portfolio.try_mint_portfolio(&s_user, &id, &s_cid),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            (m, s)
        }
        Op::UpdatePortfolio { user, cid } => {
            let m_user = mono.common.user(user);
            let m_cid = mono.common.cid(cid);
            let m = outcome!(
                mono.client.try_update_portfolio(&m_user, &m_cid),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s_cid = split.common.cid(cid);
            let s = outcome!(
                split.portfolio.try_update_portfolio(&s_user, &s_cid),
                |v| format!("{v:?}"),
                |e| code!(e)
            );
            (m, s)
        }
        Op::GetFolder { name } => {
            let m_name = mono.common.name(name);
            let m = outcome!(
                mono.client.try_get_folder(&m_name),
                |v| addr(&v),
                |e| code!(e)
            );
            let s_name = split.common.name(name);
            let s = outcome!(
                split.registry.try_get_folder(&s_name),
                |v| addr(&v),
                |e| code!(e)
            );
            (m, s)
        }
        Op::GetIdentity { user } => {
            let m_user = mono.common.user(user);
            let m = outcome!(
                mono.client.try_get_identity(&m_user),
                |v| sid(&v),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s = outcome!(
                split.registry.try_get_identity(&s_user),
                |v| sid(&v),
                |e| code!(e)
            );
            (m, s)
        }
        Op::GetTemplate { template_id: tid } => {
            let id = template_id(tid);
            let m = outcome!(
                mono.client.try_get_template(&id),
                |v| template_repr(v.template_id, &v.metadata_uri, &v.creator),
                |e| code!(e)
            );
            let s = outcome!(
                split.templates.try_get_template(&id),
                |v| template_repr(v.template_id, &v.metadata_uri, &v.creator),
                |e| code!(e)
            );
            (m, s)
        }
        Op::ListTemplates => {
            let m = list_repr(&mono.client.list_templates());
            let s = list_repr(&split.templates.list_templates());
            (Ok(m), Ok(s))
        }
        Op::GetPortfolio { user } => {
            let m_user = mono.common.user(user);
            let m = outcome!(
                mono.client.try_get_portfolio(&m_user),
                |v| portfolio_repr(&v.owner, v.template_id, &v.ipfs_cid, v.minted_at),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s = outcome!(
                split.portfolio.try_get_portfolio(&s_user),
                |v| portfolio_repr(&v.owner, v.template_id, &v.ipfs_cid, v.minted_at),
                |e| code!(e)
            );
            (m, s)
        }
        Op::VerifyPortfolio { user } => {
            let m_user = mono.common.user(user);
            let m = outcome!(
                mono.client.try_verify_portfolio(&m_user),
                |v| v.to_string(),
                |e| code!(e)
            );
            let s_user = split.common.user(user);
            let s = outcome!(
                split.portfolio.try_verify_portfolio(&s_user),
                |v| v.to_string(),
                |e| code!(e)
            );
            (m, s)
        }
    };

    if mono_result != split_result {
        return Err(format!(
            "step {index} {op:?}: result mismatch\n  monolith: {mono_result:?}\n  split:    {split_result:?}"
        ));
    }

    let mono_events = events_of_last_invocation(&mono.common.env);
    let split_events = events_of_last_invocation(&split.common.env);
    if mono_events != split_events {
        return Err(format!(
            "step {index} {op:?}: event mismatch\n  monolith: {mono_events:#?}\n  split:    {split_events:#?}"
        ));
    }

    Ok(())
}

fn final_read_ops() -> Vec<Op> {
    let mut ops = Vec::new();
    ops.push(Op::ListTemplates);
    for selector in 0..FOLDER_NAMES.len() as u8 {
        ops.push(Op::GetFolder { name: selector });
    }
    for selector in 0..USER_KEYS.len() as u8 {
        ops.push(Op::GetIdentity { user: selector });
        ops.push(Op::GetPortfolio { user: selector });
        ops.push(Op::VerifyPortfolio { user: selector });
    }
    for selector in 0..TEMPLATE_IDS.len() as u8 {
        ops.push(Op::GetTemplate {
            template_id: selector,
        });
    }
    ops
}

fn compare_ops(ops: &[Op]) -> Result<(), std::string::String> {
    let mono = new_mono();
    let split = new_split();
    for (index, op) in ops.iter().enumerate() {
        check_step(&mono, &split, index, *op)?;
    }
    for (offset, op) in final_read_ops().iter().enumerate() {
        check_step(&mono, &split, ops.len() + offset, *op)?;
    }
    Ok(())
}

pub fn compare_seed(seed: u64, steps: usize) -> Result<(), std::string::String> {
    let data = data_for_seed(seed, steps);
    compare_bytes(&data)
}

pub fn compare_bytes(data: &[u8]) -> Result<(), std::string::String> {
    let ops = ops_from_bytes(data);
    compare_ops(&ops).map_err(|err| format!("ops={ops:?}\n{err}"))
}

pub fn check_bytes(data: &[u8]) {
    if let Err(err) = compare_bytes(data) {
        panic!("differential mismatch: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_event_streams_match() {
        let ops = [
            Op::RegisterTemplate {
                admin: 0,
                template_id: 1,
                uri: 0,
            },
            Op::RegisterTemplate {
                admin: 0,
                template_id: 2,
                uri: 1,
            },
            Op::ClaimFolder { user: 1, name: 0 },
            Op::SetUserTemplate {
                user: 1,
                template_id: 2,
            },
            Op::SetUserTemplate {
                user: 1,
                template_id: 2,
            },
            Op::MintPortfolio {
                user: 1,
                template_id: 1,
                cid: 0,
            },
            Op::UpdatePortfolio { user: 1, cid: 1 },
            Op::SetUserTemplate {
                user: 1,
                template_id: 2,
            },
            Op::VerifyPortfolio { user: 1 },
            Op::GetPortfolio { user: 1 },
        ];
        compare_ops(&ops).unwrap();
    }

    #[test]
    fn validation_and_error_codes_match() {
        let mut ops = Vec::new();
        for name in 4..FOLDER_NAMES.len() as u8 {
            ops.push(Op::ClaimFolder { user: 1, name });
        }
        ops.push(Op::ClaimFolder { user: 1, name: 0 });
        ops.push(Op::ClaimFolder { user: 2, name: 0 });
        ops.push(Op::ClaimFolder { user: 1, name: 1 });
        ops.push(Op::RegisterTemplate {
            admin: 1,
            template_id: 1,
            uri: 0,
        });
        ops.push(Op::RegisterTemplate {
            admin: 0,
            template_id: 0,
            uri: 0,
        });
        for uri in 3..METADATA_URIS.len() as u8 {
            ops.push(Op::RegisterTemplate {
                admin: 0,
                template_id: 1,
                uri,
            });
        }
        ops.push(Op::RegisterTemplate {
            admin: 0,
            template_id: 1,
            uri: 0,
        });
        ops.push(Op::RegisterTemplate {
            admin: 0,
            template_id: 1,
            uri: 0,
        });
        ops.push(Op::SetUserTemplate {
            user: 1,
            template_id: 1,
        });
        ops.push(Op::MintPortfolio {
            user: 2,
            template_id: 1,
            cid: 0,
        });
        for cid in 3..CIDS.len() as u8 {
            ops.push(Op::MintPortfolio {
                user: 1,
                template_id: 1,
                cid,
            });
        }
        ops.push(Op::MintPortfolio {
            user: 1,
            template_id: 0,
            cid: 0,
        });
        ops.push(Op::MintPortfolio {
            user: 1,
            template_id: 3,
            cid: 0,
        });
        ops.push(Op::MintPortfolio {
            user: 1,
            template_id: 1,
            cid: 0,
        });
        ops.push(Op::MintPortfolio {
            user: 1,
            template_id: 1,
            cid: 0,
        });
        for cid in 3..CIDS.len() as u8 {
            ops.push(Op::UpdatePortfolio { user: 1, cid });
        }
        ops.push(Op::UpdatePortfolio { user: 2, cid: 0 });
        compare_ops(&ops).unwrap();
    }

    #[test]
    fn fixed_seeds_match() {
        for seed in 0..24u64 {
            compare_seed(seed, 24).unwrap_or_else(|err| panic!("seed {seed}: {err}"));
        }
    }
}
