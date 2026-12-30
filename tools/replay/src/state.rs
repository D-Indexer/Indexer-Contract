//! Rebuilds contract state from decoded events, following `docs/EVENTS.md`.

use std::collections::BTreeMap;

/// A decoded contract event: topic symbol plus positional data fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub ledger: u32,
    pub topic: String,
    pub data: Vec<String>,
}

/// Rebuilt state, keyed the same way the contract stores it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub admins: Vec<String>,
    pub folder_owner: BTreeMap<String, String>,
    pub owner_folder: BTreeMap<String, String>,
    pub templates: BTreeMap<u32, (String, String)>,
    pub user_template: BTreeMap<String, u32>,
    pub portfolios: BTreeMap<String, (u32, String)>,
    /// Lease mode configuration: `(period_secs, grace_secs)`.
    pub lease: Option<(u64, u64)>,
    /// Price tiers, keyed by tier index, as raw string values.
    pub tiers: BTreeMap<u32, String>,
    /// Minimum update interval in ledgers.
    pub min_update_interval: Option<u32>,
    /// Guardian set per owner, plus the threshold required to act.
    pub guardians: BTreeMap<String, (Vec<String>, u32)>,
    /// Owners that have committed a claim (commitment value is not replayed).
    pub committed: Vec<String>,
    /// Pending recovery requests, keyed by the account that requested them.
    pub recoveries: BTreeMap<String, String>,
    /// Revoked template ids, keyed by id with the revoking account as value.
    pub revoked_templates: BTreeMap<u32, String>,
    /// Records written per owner, keyed by owner with the record payload.
    pub records: BTreeMap<String, String>,
    /// Payments observed, keyed by payer with the last paid amount.
    pub payments: BTreeMap<String, String>,
    /// Template metadata, keyed by template id with the metadata payload.
    pub template_meta: BTreeMap<u32, String>,
    /// Pending admin approvals, keyed by the candidate admin with the
    /// approving admin as value.
    pub admin_approvals: BTreeMap<String, String>,
    /// Records written by an import batch, keyed by owner with the payload.
    pub imported: BTreeMap<String, String>,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one event. Unknown topics and trailing fields are ignored so
    /// appended fields stay compatible.
    pub fn apply(&mut self, event: &Event) -> Result<(), String> {
        let field = |i: usize| -> Result<&str, String> {
            event
                .data
                .get(i)
                .map(|s| s.as_str())
                .ok_or_else(|| format!("{}: missing data field {}", event.topic, i))
        };
        match event.topic.as_str() {
            "init" => {
                let admin = field(0)?.to_string();
                if !self.admins.contains(&admin) {
                    self.admins.push(admin);
                }
            }
            "adm_add" => {
                let new_admin = field(1)?.to_string();
                if !self.admins.contains(&new_admin) {
                    self.admins.push(new_admin);
                }
            }
            "adm_rm" => {
                let target = field(1)?;
                self.admins.retain(|a| a != target);
            }
            "folder_cl" => {
                let owner = field(0)?.to_string();
                let folder = field(1)?.to_string();
                self.folder_owner.insert(folder.clone(), owner.clone());
                self.owner_folder.insert(owner, folder);
            }
            "tmpl_reg" => {
                let id = parse_u32(field(0)?)?;
                let uri = field(1)?.to_string();
                let creator = field(2)?.to_string();
                self.templates.insert(id, (uri, creator));
            }
            "tmpl_set" => {
                let owner = field(0)?.to_string();
                let id = parse_u32(field(1)?)?;
                self.user_template.insert(owner.clone(), id);
                if let Some(portfolio) = self.portfolios.get_mut(&owner) {
                    portfolio.0 = id;
                }
            }
            "port_mint" => {
                let owner = field(0)?.to_string();
                let id = parse_u32(field(1)?)?;
                let cid = field(2)?.to_string();
                self.portfolios.insert(owner.clone(), (id, cid));
                self.user_template.insert(owner, id);
            }
            "port_upd" => {
                let owner = field(0)?.to_string();
                let cid = field(1)?.to_string();
                match self.portfolios.get_mut(&owner) {
                    Some(portfolio) => portfolio.1 = cid,
                    None => return Err(format!("port_upd for unminted owner {}", owner)),
                }
            }
            "lease_set" => {
                // [admin, period_secs, grace_secs]
                let _admin = field(0)?;
                let period = parse_u64(field(1)?)?;
                let grace = parse_u64(field(2)?)?;
                self.lease = Some((period, grace));
            }
            "tiers_set" => {
                // [admin, tiers]
                let _admin = field(0)?;
                let tiers = field(1)?;
                self.tiers.clear();
                for (idx, raw) in tiers.split(',').enumerate() {
                    if raw.is_empty() {
                        continue;
                    }
                    self.tiers.insert(idx as u32, raw.to_string());
                }
            }
            "upd_int" => {
                // [admin, ledgers]
                let _admin = field(0)?;
                let ledgers = parse_u32(field(1)?)?;
                self.min_update_interval = Some(ledgers);
            }
            "guard_set" => {
                // [owner, guardians, threshold]
                let owner = field(0)?.to_string();
                let guardians_raw = field(1)?;
                let threshold = parse_u32(field(2)?)?;
                let guardians: Vec<String> = guardians_raw
                    .split(',')
                    .filter(|g| !g.is_empty())
                    .map(|g| g.to_string())
                    .collect();
                self.guardians.insert(owner, (guardians, threshold));
            }
            "commit" => {
                // [owner] — the commitment itself is deliberately not emitted.
                let owner = field(0)?.to_string();
                if !self.committed.contains(&owner) {
                    self.committed.push(owner);
                }
            }
            "rec_init" => {
                let owner = field(0)?.to_string();
                let target = field(1)?.to_string();
                self.recoveries.insert(owner, target);
            }
            "rec_done" => {
                let owner = field(0)?.to_string();
                self.recoveries.remove(&owner);
            }
            "tmpl_rev" => {
                let id = parse_u32(field(0)?)?;
                let revoker = field(1)?.to_string();
                self.revoked_templates.insert(id, revoker);
            }
            "rec_set" => {
                let owner = field(0)?.to_string();
                let payload = field(1)?.to_string();
                self.records.insert(owner, payload);
            }
            "pay" => {
                let payer = field(0)?.to_string();
                let amount = field(1)?.to_string();
                self.payments.insert(payer, amount);
            }
            "tmpl_meta" => {
                // [template_id, metadata]
                let id = parse_u32(field(0)?)?;
                let metadata = field(1)?.to_string();
                self.template_meta.insert(id, metadata);
            }
            "adm_ap" => {
                // [approver, candidate]
                let approver = field(0)?.to_string();
                let candidate = field(1)?.to_string();
                self.admin_approvals.insert(candidate, approver);
            }
            "imported" => {
                // [owner, payload]
                let owner = field(0)?.to_string();
                let payload = field(1)?.to_string();
                self.imported.insert(owner, payload);
            }
            other => return Err(format!("unknown event topic {}", other)),
        }
        Ok(())
    }

    /// Every account that owns state in this snapshot, sorted and deduplicated.
    ///
    /// Used by the state export tool to enumerate owners before reading their
    /// ledger entries. Covers folder owners, portfolio owners, template
    /// creators, record writers and import targets.
    pub fn owners(&self) -> Vec<String> {
        let mut owners: Vec<String> = Vec::new();
        owners.extend(self.owner_folder.keys().cloned());
        owners.extend(self.portfolios.keys().cloned());
        owners.extend(self.user_template.keys().cloned());
        owners.extend(self.records.keys().cloned());
        owners.extend(self.imported.keys().cloned());
        owners.extend(self.guardians.keys().cloned());
        owners.extend(self.recoveries.keys().cloned());
        owners.extend(self.templates.values().map(|(_, creator)| creator.clone()));
        owners.sort();
        owners.dedup();
        owners
    }

    /// Applies events in ledger order.
    pub fn replay(events: &[Event]) -> Result<Self, String> {
        let mut sorted = events.to_vec();
        sorted.sort_by_key(|e| e.ledger);
        let mut state = Self::new();
        for event in &sorted {
            state.apply(event)?;
        }
        Ok(state)
    }
}

fn parse_u32(raw: &str) -> Result<u32, String> {
    raw.parse::<u32>()
        .map_err(|_| format!("invalid u32 {:?}", raw))
}

fn parse_u64(raw: &str) -> Result<u64, String> {
    raw.parse::<u64>()
        .map_err(|_| format!("invalid u64 {:?}", raw))
}

/// One difference between rebuilt and live state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diff {
    pub key: String,
    pub rebuilt: Option<String>,
    pub live: Option<String>,
}

/// Compares rebuilt state against live reads. Empty result means no diffs.
pub fn diff(rebuilt: &State, live: &State) -> Vec<Diff> {
    let mut diffs = Vec::new();
    let mut admins_rebuilt = rebuilt.admins.clone();
    let mut admins_live = live.admins.clone();
    admins_rebuilt.sort();
    admins_live.sort();
    if admins_rebuilt != admins_live {
        diffs.push(Diff {
            key: "admins".to_string(),
            rebuilt: Some(admins_rebuilt.join(",")),
            live: Some(admins_live.join(",")),
        });
    }
    diff_map(
        &mut diffs,
        "folder_owner",
        &rebuilt.folder_owner,
        &live.folder_owner,
    );
    diff_map(
        &mut diffs,
        "owner_folder",
        &rebuilt.owner_folder,
        &live.owner_folder,
    );
    diff_map(
        &mut diffs,
        "user_template",
        &rebuilt.user_template,
        &live.user_template,
    );
    let templates_rebuilt: BTreeMap<u32, String> = rebuilt
        .templates
        .iter()
        .map(|(k, (uri, creator))| (*k, format!("{}|{}", uri, creator)))
        .collect();
    let templates_live: BTreeMap<u32, String> = live
        .templates
        .iter()
        .map(|(k, (uri, creator))| (*k, format!("{}|{}", uri, creator)))
        .collect();
    diff_map(&mut diffs, "template", &templates_rebuilt, &templates_live);
    let portfolios_rebuilt: BTreeMap<String, String> = rebuilt
        .portfolios
        .iter()
        .map(|(k, (id, cid))| (k.clone(), format!("{}|{}", id, cid)))
        .collect();
    let portfolios_live: BTreeMap<String, String> = live
        .portfolios
        .iter()
        .map(|(k, (id, cid))| (k.clone(), format!("{}|{}", id, cid)))
        .collect();
    diff_map(
        &mut diffs,
        "portfolio",
        &portfolios_rebuilt,
        &portfolios_live,
    );
    if rebuilt.lease != live.lease {
        diffs.push(Diff {
            key: "lease".to_string(),
            rebuilt: rebuilt.lease.map(|(p, g)| format!("{}|{}", p, g)),
            live: live.lease.map(|(p, g)| format!("{}|{}", p, g)),
        });
    }
    diff_map(&mut diffs, "tiers", &rebuilt.tiers, &live.tiers);
    if rebuilt.min_update_interval != live.min_update_interval {
        diffs.push(Diff {
            key: "min_update_interval".to_string(),
            rebuilt: rebuilt.min_update_interval.map(|v| v.to_string()),
            live: live.min_update_interval.map(|v| v.to_string()),
        });
    }
    let guardians_rebuilt: BTreeMap<String, String> = rebuilt
        .guardians
        .iter()
        .map(|(k, (gs, t))| (k.clone(), format!("{}|{}", gs.join(","), t)))
        .collect();
    let guardians_live: BTreeMap<String, String> = live
        .guardians
        .iter()
        .map(|(k, (gs, t))| (k.clone(), format!("{}|{}", gs.join(","), t)))
        .collect();
    diff_map(&mut diffs, "guardians", &guardians_rebuilt, &guardians_live);
    let mut committed_rebuilt = rebuilt.committed.clone();
    let mut committed_live = live.committed.clone();
    committed_rebuilt.sort();
    committed_live.sort();
    if committed_rebuilt != committed_live {
        diffs.push(Diff {
            key: "committed".to_string(),
            rebuilt: Some(committed_rebuilt.join(",")),
            live: Some(committed_live.join(",")),
        });
    }
    diff_map(
        &mut diffs,
        "recovery",
        &rebuilt.recoveries,
        &live.recoveries,
    );
    diff_map(
        &mut diffs,
        "revoked_template",
        &rebuilt.revoked_templates,
        &live.revoked_templates,
    );
    diff_map(&mut diffs, "record", &rebuilt.records, &live.records);
    diff_map(&mut diffs, "payment", &rebuilt.payments, &live.payments);
    diff_map(
        &mut diffs,
        "template_meta",
        &rebuilt.template_meta,
        &live.template_meta,
    );
    diff_map(
        &mut diffs,
        "admin_approval",
        &rebuilt.admin_approvals,
        &live.admin_approvals,
    );
    diff_map(&mut diffs, "imported", &rebuilt.imported, &live.imported);
    diffs
}

fn diff_map<K: Ord + std::fmt::Display, V: PartialEq + std::fmt::Display>(
    diffs: &mut Vec<Diff>,
    prefix: &str,
    rebuilt: &BTreeMap<K, V>,
    live: &BTreeMap<K, V>,
) {
    let mut keys: Vec<&K> = rebuilt.keys().chain(live.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        let r = rebuilt.get(key);
        let l = live.get(key);
        if r != l {
            diffs.push(Diff {
                key: format!("{}:{}", prefix, key),
                rebuilt: r.map(|v| v.to_string()),
                live: l.map(|v| v.to_string()),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(ledger: u32, topic: &str, data: &[&str]) -> Event {
        Event {
            ledger,
            topic: topic.to_string(),
            data: data.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn decodes_every_documented_topic() {
        let events = vec![
            ev(1, "init", &["GADMIN"]),
            ev(2, "adm_add", &["GADMIN", "GADMIN2"]),
            ev(3, "adm_rm", &["GADMIN", "GADMIN2"]),
            ev(4, "folder_cl", &["GOWNER", "folder-1"]),
            ev(5, "tmpl_reg", &["7", "ipfs://tmpl", "GOWNER"]),
            ev(6, "tmpl_set", &["GOWNER", "7"]),
            ev(7, "port_mint", &["GOWNER", "7", "cid-1"]),
            ev(8, "port_upd", &["GOWNER", "cid-2"]),
            ev(9, "rec_init", &["GOWNER", "GNEW"]),
            ev(10, "rec_done", &["GOWNER"]),
            ev(11, "tmpl_rev", &["7", "GADMIN"]),
            ev(12, "rec_set", &["GOWNER", "payload"]),
            ev(13, "pay", &["GOWNER", "100"]),
            ev(14, "tmpl_meta", &["7", "{\"name\":\"tmpl\"}"]),
            ev(15, "adm_ap", &["GADMIN", "GADMIN2"]),
            ev(16, "imported", &["GOWNER", "imported-payload"]),
        ];
        let state = State::replay(&events).expect("all documented topics decode");
        assert_eq!(state.admins, vec!["GADMIN".to_string()]);
        assert_eq!(
            state.folder_owner.get("folder-1").map(String::as_str),
            Some("GOWNER")
        );
        assert_eq!(
            state.owner_folder.get("GOWNER").map(String::as_str),
            Some("folder-1")
        );
        assert_eq!(
            state.templates.get(&7),
            Some(&("ipfs://tmpl".to_string(), "GOWNER".to_string()))
        );
        assert_eq!(state.user_template.get("GOWNER"), Some(&7));
        assert_eq!(
            state.portfolios.get("GOWNER"),
            Some(&(7, "cid-2".to_string()))
        );
        assert!(state.recoveries.is_empty());
        assert_eq!(state.revoked_templates.get(&7).map(String::as_str), Some("GADMIN"));
        assert_eq!(state.records.get("GOWNER").map(String::as_str), Some("payload"));
        assert_eq!(state.payments.get("GOWNER").map(String::as_str), Some("100"));
        assert_eq!(
            state.template_meta.get(&7).map(String::as_str),
            Some("{\"name\":\"tmpl\"}")
        );
        assert_eq!(
            state.admin_approvals.get("GADMIN2").map(String::as_str),
            Some("GADMIN")
        );
        assert_eq!(
            state.imported.get("GOWNER").map(String::as_str),
            Some("imported-payload")
        );
    }

    #[test]
    fn owners_enumerates_every_state_holder() {
        let events = vec![
            ev(1, "folder_cl", &["GOWNER", "folder-1"]),
            ev(2, "tmpl_reg", &["7", "ipfs://tmpl", "GCREATOR"]),
            ev(3, "port_mint", &["GPORT", "7", "cid-1"]),
            ev(4, "rec_set", &["GREC", "payload"]),
            ev(5, "imported", &["GIMPORT", "payload"]),
        ];
        let state = State::replay(&events).unwrap();
        let owners = state.owners();
        assert_eq!(
            owners,
            vec![
                "GCREATOR".to_string(),
                "GIMPORT".to_string(),
                "GOWNER".to_string(),
                "GPORT".to_string(),
                "GREC".to_string(),
            ]
        );
    }

    #[test]
    fn recovery_is_pending_until_done() {
        let pending = State::replay(&[ev(1, "rec_init", &["GOWNER", "GNEW"])]).unwrap();
        assert_eq!(
            pending.recoveries.get("GOWNER").map(String::as_str),
            Some("GNEW")
        );
        let done = State::replay(&[
            ev(1, "rec_init", &["GOWNER", "GNEW"]),
            ev(2, "rec_done", &["GOWNER"]),
        ])
        .unwrap();
        assert!(done.recoveries.is_empty());
    }

    #[test]
    fn unknown_topic_is_rejected() {
        let err = State::replay(&[ev(1, "nope", &[])]).unwrap_err();
        assert!(err.contains("unknown event topic"));
    }

    #[test]
    fn diff_reports_new_state_maps() {
        let mut rebuilt = State::new();
        rebuilt
            .records
            .insert("GOWNER".to_string(), "payload".to_string());
        let live = State::new();
        let diffs = diff(&rebuilt, &live);
        assert!(diffs.iter().any(|d| d.key == "record:GOWNER"));
    }
}
