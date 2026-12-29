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
    /// Price tiers, keyed by max label length, valued by fee amount.
    pub tiers: BTreeMap<u32, String>,
    /// Minimum update interval in ledgers; `None` when unlimited (zero).
    pub min_update_interval: Option<u32>,
    /// Guardian set per owner, plus the threshold required to act.
    pub guardians: BTreeMap<String, (Vec<String>, u32)>,
    /// Owners that have committed a claim (commitment value is not replayed).
    pub committed: Vec<String>,
    /// Pending recovery requests, keyed by the original owner.
    pub recoveries: BTreeMap<String, String>,
    /// Revoked folder names, keyed by name with `admin|reason_code`.
    pub revoked_folders: BTreeMap<String, String>,
    /// Text records, keyed by `folder_name/key`.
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

    /// Applies one event. Appended fields are tolerated so newer emitters stay
    /// compatible with older replayers.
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
                // Full event: [owner, folder_name, fee_paid, expiry].
                // Static owner-filtered duplicate: [owner, folder_name].
                let owner = field(0)?.to_string();
                let folder = field(1)?.to_string();

                if let Some(prev_owner) = self.folder_owner.get(&folder).cloned() {
                    if prev_owner != owner
                        && self.owner_folder.get(&prev_owner).map(String::as_str)
                            == Some(folder.as_str())
                    {
                        self.owner_folder.remove(&prev_owner);
                    }
                }
                if let Some(prev_folder) = self.owner_folder.get(&owner).cloned() {
                    if prev_folder != folder {
                        if self.folder_owner.get(&prev_folder).map(String::as_str)
                            == Some(owner.as_str())
                        {
                            self.folder_owner.remove(&prev_folder);
                        }
                        self.expiries.remove(&prev_folder);
                    }
                }
                self.folder_owner.insert(folder.clone(), owner.clone());
                self.owner_folder.insert(owner.clone(), folder.clone());
                self.committed.retain(|o| o != &owner);
                if event.data.len() >= 4 {
                    match parse_option_u64(field(3)?)? {
                        Some(expiry) => {
                            self.expiries.insert(folder, expiry);
                        }
                        None => {
                            self.expiries.remove(&folder);
                        }
                    }
                }
            }
            "folder_rn" => {
                // [owner, folder_name, expiry, fee_paid]
                let folder = field(1)?.to_string();
                let expiry = parse_u64(field(2)?)?;
                self.expiries.insert(folder, expiry);
            }
            "tmpl_reg" => {
                // [template_id, metadata_uri, creator, seq]
                let id = parse_u32(field(0)?)?;
                let uri = field(1)?.to_string();
                let creator = field(2)?.to_string();
                self.templates.insert(id, (uri, creator));
            }
            "tmpl_set" => {
                // Full: [owner, template_id, seq]; filtered: [owner, template_id].
                let owner = field(0)?.to_string();
                let id = parse_u32(field(1)?)?;
                self.assign_template(owner, id);
            }
            "port_mint" => {
                // Full: [owner, template_id, ipfs_cid, slot, seq];
                // filtered: [owner, template_id, ipfs_cid].
                let owner = field(0)?.to_string();
                let id = parse_u32(field(1)?)?;
                let cid = field(2)?.to_string();
                self.portfolios.insert(owner.clone(), (id, cid));
                self.assign_template(owner, id);
            }
            "port_upd" => {
                // Full: [owner, ipfs_cid, previous_cid]; filtered: [owner, ipfs_cid].
                let owner = field(0)?.to_string();
                let cid = field(1)?.to_string();
                match self.portfolios.get_mut(&owner) {
                    Some(portfolio) => portfolio.1 = cid,
                    None => return Err(format!("port_upd for unminted owner {}", owner)),
                }
            }
            "port_burn" => {
                // [owner, token_id]
                let owner = field(0)?;
                self.portfolios.remove(owner);
            }
            "lease_set" => {
                // [admin, period_secs, grace_secs]; (0, 0) clears lease mode.
                let _admin = field(0)?;
                let period = parse_u64(field(1)?)?;
                let grace = parse_u64(field(2)?)?;
                self.lease = if period == 0 {
                    None
                } else {
                    Some((period, grace))
                };
            }
            "tiers_set" => {
                // [admin, tiers] with tiers rendered as "max_len=amount,...".
                let _admin = field(0)?;
                self.tiers = parse_tiers(field(1)?)?;
            }
            "upd_int" => {
                // [admin, ledgers]; zero disables the interval.
                let _admin = field(0)?;
                let ledgers = parse_u32(field(1)?)?;
                self.min_update_interval = if ledgers == 0 { None } else { Some(ledgers) };
            }
            "guard_set" => {
                // [owner, guardians (comma-separated), threshold]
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
                // [guardian, owner, new_owner]
                let owner = field(1)?.to_string();
                let target = field(2)?.to_string();
                self.recoveries.insert(owner, target);
            }
            "rec_appr" => {}
            "rec_cxl" => {
                // [owner, new_owner]
                let owner = field(0)?;
                self.recoveries.remove(owner);
            }
            "rec_exec" => {
                // [owner, new_owner, folder_name]
                let old = field(0)?.to_string();
                let new = field(1)?.to_string();
                let folder = field(2)?.to_string();
                self.recoveries.remove(&old);
                self.folder_owner.insert(folder.clone(), new.clone());
                self.owner_folder.remove(&old);
                self.owner_folder.insert(new.clone(), folder);
                if let Some(portfolio) = self.portfolios.remove(&old) {
                    self.portfolios.insert(new.clone(), portfolio);
                }
                if let Some(template) = self.user_template.remove(&old) {
                    self.user_template.insert(new.clone(), template);
                }
                if let Some(guardians) = self.guardians.remove(&old) {
                    self.guardians.insert(new.clone(), guardians);
                }
                if let Some(status) = self.portfolio_status.remove(&old) {
                    self.portfolio_status.insert(new.clone(), status);
                }
                let had_commit = self.committed.contains(&old);
                self.committed.retain(|o| o != &old);
                if had_commit && !self.committed.contains(&new) {
                    self.committed.push(new);
                }
            }
            "rec_set" => {
                // [owner, folder_name, key, value]
                let folder = field(1)?;
                let key = field(2)?;
                let value = field(3)?.to_string();
                self.records.insert(format!("{folder}/{key}"), value);
            }
            "rec_rm" => {
                // Record removal: [owner, folder_name, key];
                // recovery guardian removal helper: [owner, guardian].
                if event.data.len() >= 3 {
                    let folder = field(1)?;
                    let key = field(2)?;
                    self.records.remove(&format!("{folder}/{key}"));
                }
            }
            "pay_set" => {
                // [owner, folder_name, payment]
                let folder = field(1)?.to_string();
                let payment = field(2)?.to_string();
                self.payment_addresses.insert(folder, payment);
            }
            "pay_clr" => {
                // [owner, folder_name]
                let folder = field(1)?;
                self.payment_addresses.remove(folder);
            }
            "port_flag" => {
                // [admin, owner, flag, reason_code, status]
                let owner = field(1)?.to_string();
                let status = if event.data.len() >= 5 {
                    normalize_status(field(4)?)?
                } else {
                    status_from_legacy(field(2)?)?
                };
                self.set_portfolio_status(owner, status);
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

fn parse_bool(raw: &str) -> Result<bool, String> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("invalid bool {:?}", raw)),
    }
}

fn parse_option_u64(raw: &str) -> Result<Option<u64>, String> {
    if raw == "none" || raw.is_empty() {
        Ok(None)
    } else {
        parse_u64(raw).map(Some)
    }
}

fn parse_tiers(raw: &str) -> Result<BTreeMap<u32, String>, String> {
    let mut tiers = BTreeMap::new();
    if raw.is_empty() {
        return Ok(tiers);
    }
    for part in raw.split(',') {
        let (max_len, amount) = part
            .split_once('=')
            .ok_or_else(|| format!("invalid tier {:?}", part))?;
        tiers.insert(parse_u32(max_len)?, amount.to_string());
    }
    Ok(tiers)
}

fn normalize_status(raw: &str) -> Result<String, String> {
    match raw {
        "Visible" | "Flagged" | "Hidden" => Ok(raw.to_string()),
        _ => Err(format!("invalid portfolio status {:?}", raw)),
    }
}

fn status_from_legacy(raw: &str) -> Result<String, String> {
    match parse_u32(raw)? {
        0 => Ok("Visible".to_string()),
        1 => Ok("Hidden".to_string()),
        2 => Ok("Flagged".to_string()),
        other => Err(format!("invalid legacy portfolio flag {}", other)),
    }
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
        "revoked",
        &rebuilt.revoked_folders,
        &live.revoked_folders,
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
    fn folds_documented_event_topics() {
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
            state.folder_owner.get("alice.folder").map(String::as_str),
            Some("GOWNER")
        );
        assert_eq!(
            state.owner_folder.get("GOWNER").map(String::as_str),
            Some("alice.folder")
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
        assert_eq!(state.template_usage.get(&7), Some(&1));
        assert!(state.recoveries.is_empty());
        assert_eq!(
            state.records.get("alice.folder/kyc").map(String::as_str),
            Some("verified")
        );
        assert_eq!(
            state
                .payment_addresses
                .get("alice.folder")
                .map(String::as_str),
            Some("GPAY")
        );
        assert_eq!(state.expiries.get("alice.folder"), Some(&999));
        assert_eq!(state.lease, Some((3600, 0)));
        assert_eq!(state.tiers.get(&3).map(String::as_str), Some("100"));
        assert_eq!(state.tiers.get(&10).map(String::as_str), Some("50"));
        assert_eq!(state.min_update_interval, None);
        assert_eq!(
            state.guardians.get("GOWNER"),
            Some(&(vec!["G1".to_string(), "G2".to_string()], 2))
        );
    }

    #[test]
    fn recovery_is_pending_until_cancelled_or_executed() {
        let pending = State::replay(&[ev(1, "rec_init", &["GG", "GOWNER", "GNEW"])]).unwrap();
        assert_eq!(
            pending.recoveries.get("GOWNER").map(String::as_str),
            Some("GNEW")
        );
        let cancelled = State::replay(&[
            ev(1, "rec_init", &["GG", "GOWNER", "GNEW"]),
            ev(2, "rec_cxl", &["GOWNER", "GNEW"]),
        ])
        .unwrap();
        assert!(cancelled.recoveries.is_empty());

        let executed = State::replay(&[
            ev(1, "folder_cl", &["GOWNER", "alice.folder", "0", "none"]),
            ev(2, "rec_set", &["GOWNER", "alice.folder", "kyc", "yes"]),
            ev(3, "rec_init", &["GG", "GOWNER", "GNEW"]),
            ev(4, "rec_exec", &["GOWNER", "GNEW", "alice.folder"]),
        ])
        .unwrap();
        assert!(executed.recoveries.is_empty());
        assert_eq!(
            executed.owner_folder.get("GNEW").map(String::as_str),
            Some("alice.folder")
        );
        assert!(!executed.owner_folder.contains_key("GOWNER"));
        assert_eq!(
            executed
                .folder_owner
                .get("alice.folder")
                .map(String::as_str),
            Some("GNEW")
        );
        assert_eq!(
            executed.records.get("alice.folder/kyc").map(String::as_str),
            Some("yes")
        );
    }

    #[test]
    fn claim_releases_previous_mapping_and_clears_commit() {
        let state = State::replay(&[
            ev(1, "folder_cl", &["GOWNER", "old.folder", "0", "50"]),
            ev(2, "commit", &["GOWNER"]),
            ev(3, "folder_cl", &["GOWNER", "new.folder", "0", "100"]),
            ev(4, "folder_cl", &["GOWNER", "new.folder"]),
        ])
        .unwrap();
        assert!(!state.folder_owner.contains_key("old.folder"));
        assert!(!state.expiries.contains_key("old.folder"));
        assert_eq!(state.expiries.get("new.folder"), Some(&100));
        assert!(state.committed.is_empty());
    }

    #[test]
    fn revoked_folder_clears_owner_state_and_records() {
        let state = State::replay(&[
            ev(1, "folder_cl", &["GOWNER", "alice.folder", "0", "50"]),
            ev(2, "guard_set", &["GOWNER", "G1", "1"]),
            ev(3, "tmpl_set", &["GOWNER", "7"]),
            ev(4, "port_mint", &["GOWNER", "7", "cid", "0", "0"]),
            ev(5, "rec_set", &["GOWNER", "alice.folder", "kyc", "yes"]),
            ev(6, "pay_set", &["GOWNER", "alice.folder", "GPAY"]),
            ev(7, "rec_init", &["G1", "GOWNER", "GNEW"]),
            ev(
                8,
                "folder_rv",
                &[
                    "GADMIN",
                    "alice.folder",
                    "GOWNER",
                    "7",
                    "true",
                    "true",
                    "true",
                ],
            ),
        ])
        .unwrap();
        assert!(state.folder_owner.is_empty());
        assert!(state.owner_folder.is_empty());
        assert!(state.portfolios.is_empty());
        assert!(state.user_template.is_empty());
        assert!(state.guardians.is_empty());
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
    fn duplicate_filtered_events_do_not_double_count_template_usage() {
        let state = State::replay(&[
            ev(1, "port_mint", &["GOWNER", "7", "cid", "0", "0"]),
            ev(2, "port_mint", &["GOWNER", "7", "cid"]),
            ev(3, "tmpl_set", &["GOWNER", "7", "0"]),
            ev(4, "tmpl_set", &["GOWNER", "7"]),
        ])
        .unwrap();
        assert_eq!(state.template_usage.get(&7), Some(&1));
        assert_eq!(
            state.portfolios.get("GOWNER"),
            Some(&(7, "cid".to_string()))
        );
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
            .insert("alice.folder/kyc".to_string(), "payload".to_string());
        rebuilt
            .payment_addresses
            .insert("alice.folder".to_string(), "GPAY".to_string());
        rebuilt.expiries.insert("alice.folder".to_string(), 10);
        rebuilt.template_usage.insert(1, 2);
        rebuilt
            .revoked_folders
            .insert("bad.folder".into(), "GADMIN|1".into());
        let live = State::new();
        let diffs = diff(&rebuilt, &live);
        assert!(diffs.iter().any(|d| d.key == "record:alice.folder/kyc"));
        assert!(diffs
            .iter()
            .any(|d| d.key == "payment_address:alice.folder"));
        assert!(diffs.iter().any(|d| d.key == "expiry:alice.folder"));
        assert!(diffs.iter().any(|d| d.key == "template_usage:1"));
        assert!(diffs.iter().any(|d| d.key == "revoked:bad.folder"));
    }
}
