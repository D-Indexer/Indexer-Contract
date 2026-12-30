use soroban_sdk::{symbol_short, Address, Env, String, Symbol, Vec};

use crate::access_control::{require_admin, require_not_blocked, require_owner};
use crate::constants::{
    MAX_BATCH_REGISTER, MAX_PENDING_TEMPLATE_SUBMISSIONS, MAX_TEMPLATES, MAX_TEMPLATE_PAGE_SIZE,
};
use crate::errors::ContractError;
use crate::events;
use crate::identity_map;
use crate::storage;
use crate::types::{PortfolioNFT, Template, TemplateMeta, TemplateSubmission};
use crate::validation;

/// Maximum number of tags allowed on a single template's metadata.
pub const MAX_TEMPLATE_TAGS: u32 = 5;

/// Validates template metadata attributes before they are persisted.
///
/// Rules:
/// - `tags` may hold at most [`MAX_TEMPLATE_TAGS`] entries;
/// - `min_schema` must not exceed `max_schema`.
pub fn validate_template_meta(meta: &TemplateMeta) -> Result<(), ContractError> {
    if meta.tags.len() > MAX_TEMPLATE_TAGS {
        return Err(ContractError::InvalidTemplateMeta);
    }
    if meta.min_schema > meta.max_schema {
        return Err(ContractError::InvalidTemplateMeta);
    }
    Ok(())
}

/// Returns `true` when `schema_version` falls inside the template's declared
/// `min_schema..=max_schema` compatibility window.
pub fn schema_is_compatible(meta: &TemplateMeta, schema_version: u32) -> bool {
    schema_version >= meta.min_schema && schema_version <= meta.max_schema
}

/// Rejects a template/schema pair that is outside the template's declared
/// compatibility window. Templates without metadata are treated as compatible
/// with every schema version so that legacy templates keep working.
fn require_schema_compatible(
    env: &Env,
    template_id: u32,
    schema_version: u32,
) -> Result<(), ContractError> {
    if let Some(meta) = storage::get_template_meta(env, template_id) {
        if !schema_is_compatible(&meta, schema_version) {
            return Err(ContractError::TemplateSchemaMismatch);
        }
    }
    Ok(())
}

/// Appends `template_id` to the per-category index for `category`.
///
/// Index bounds: the category index is append-only and shares the global
/// `MAX_TEMPLATES` ceiling, so a single category can never hold more than
/// `MAX_TEMPLATES` entries. Because a template is registered at most once,
/// the index length is also bounded by the number of registered templates.
fn index_template_category(env: &Env, category: &Symbol, template_id: u32) {
    let mut index = storage::get_category_index(env, category);
    if index.len() >= MAX_TEMPLATES {
        return;
    }
    if !index.contains(template_id) {
        index.push_back(template_id);
        storage::save_category_index(env, category, &index);
    }
}

/// Validated, side-effect-free description of a template registration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterTemplatePlan {
    pub template: Template,
}

/// Pure validation phase: checks auth and state, performs no writes.
pub fn plan_register_template(
    env: &Env,
    admin: &Address,
    template_id: u32,
    metadata_uri: &String,
) -> Result<RegisterTemplatePlan, ContractError> {
    require_admin(env, admin)?;
    validation::require_valid_template_id(template_id)?;
    validation::require_valid_metadata_uri(metadata_uri)?;
    if storage::get_template(env, template_id).is_some() {
        return Err(ContractError::TemplateAlreadyExists);
    }
    let list = storage::get_template_list(env);
    if list.len() >= MAX_TEMPLATES {
        return Err(ContractError::TemplateLimitReached);
    }

    let _ = list;
    let template = Template {
        template_id,
        metadata_uri: metadata_uri.clone(),
        creator: admin.clone(),
    };
    Ok(RegisterTemplatePlan { template })
}

/// Write phase for [`plan_register_template`]: persists the template, updates
/// the global list and emits `tmpl_reg`.
pub fn apply_register_template(env: &Env, plan: &RegisterTemplatePlan) {
    let list = storage::get_template_list(env);
    storage::save_template_with_list(env, &plan.template, list);
    events::template_registered(
        env,
        plan.template.template_id,
        &plan.template.metadata_uri,
        &plan.template.creator,
    );
}

/// Registers a template and, when provided, its metadata attributes.
///
/// `meta` is validated before any write; on success the template is stored,
/// the per-category index is updated and `tmpl_meta` is emitted.
pub fn register_template_with_meta(
    env: &Env,
    admin: &Address,
    template_id: u32,
    metadata_uri: &String,
    meta: &TemplateMeta,
) -> Result<(), ContractError> {
    validate_template_meta(meta)?;
    let plan = plan_register_template(env, admin, template_id, metadata_uri)?;
    apply_register_template(env, &plan);
    storage::set_template_meta(env, template_id, meta);
    index_template_category(env, &meta.category, template_id);
    events::template_meta_set(env, template_id, meta);
    Ok(())
}

/// Admin write path: sets or replaces the metadata attributes of an existing
/// template. Validates tags and schema bounds, updates the category index and
/// emits `tmpl_meta`.
pub fn set_template_meta(
    env: &Env,
    admin: &Address,
    template_id: u32,
    meta: &TemplateMeta,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    validation::require_valid_template_id(template_id)?;
    if storage::get_template(env, template_id).is_none() {
        return Err(ContractError::TemplateNotFound);
    }
    validate_template_meta(meta)?;
    storage::set_template_meta(env, template_id, meta);
    index_template_category(env, &meta.category, template_id);
    events::template_meta_set(env, template_id, meta);
    Ok(())
}

/// Designer write path: a designer may set metadata only for templates they
/// submitted and that were approved (recorded via `set_template_designer`).
pub fn set_template_meta_by_designer(
    env: &Env,
    designer: &Address,
    template_id: u32,
    meta: &TemplateMeta,
) -> Result<(), ContractError> {
    designer.require_auth();
    require_not_blocked(env, &[designer])?;
    validation::require_valid_template_id(template_id)?;
    if storage::get_template(env, template_id).is_none() {
        return Err(ContractError::TemplateNotFound);
    }
    let owner_designer = storage::get_template_designer(env, template_id);
    if owner_designer.as_ref() != Some(designer) {
        return Err(ContractError::Unauthorized);
    }
    validate_template_meta(meta)?;
    storage::set_template_meta(env, template_id, meta);
    index_template_category(env, &meta.category, template_id);
    events::template_meta_set(env, template_id, meta);
    Ok(())
}

/// Returns the metadata attributes for `template_id`, if any were set.
pub fn get_template_meta(env: &Env, template_id: u32) -> Result<TemplateMeta, ContractError> {
    validation::require_valid_template_id(template_id)?;
    storage::get_template_meta(env, template_id).ok_or(ContractError::TemplateMetaNotFound)
}

/// Paginated listing of templates in `category`.
///
/// `start` is the zero-based offset into the per-category index and `limit`
/// caps the number of returned IDs. The index is bounded by `MAX_TEMPLATES`
/// (see [`index_template_category`]), so `start` beyond the index length
/// yields an empty vector.
pub fn list_templates_by_category(
    env: &Env,
    category: &Symbol,
    start: u32,
    limit: u32,
) -> Vec<u32> {
    let index = storage::get_category_index(env, category);
    let mut out = Vec::new(env);
    if limit == 0 || start >= index.len() {
        return out;
    }
    let end = core::cmp::min(index.len(), start.saturating_add(limit));
    let mut i = start;
    while i < end {
        if let Some(id) = index.get(i) {
            out.push_back(id);
        }
        i += 1;
    }
    out
}

/// Registers up to `MAX_BATCH_REGISTER` templates atomically: every item is
/// validated before any is written, so one invalid item writes nothing.
/// Emits one `tmpl_reg` per item, in input order.
pub fn register_templates(
    env: &Env,
    admin: &Address,
    items: &Vec<(u32, String)>,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let count = items.len();
    if count == 0 || count > MAX_BATCH_REGISTER {
        return Err(ContractError::InvalidBatchSize);
    }
    let mut seen: Vec<u32> = Vec::new(env);
    for (template_id, metadata_uri) in items.iter() {
        validation::require_valid_template_id(template_id)?;
        validation::require_valid_metadata_uri(&metadata_uri)?;
        if seen.contains(template_id) || storage::get_template(env, template_id).is_some() {
            return Err(ContractError::TemplateAlreadyExists);
        }
        seen.push_back(template_id);
    }
    if storage::get_template_list(env).len() + count > MAX_TEMPLATES {
        return Err(ContractError::TemplateLimitReached);
    }

    for (template_id, metadata_uri) in items.iter() {
        let template = Template {
            template_id,
            metadata_uri: metadata_uri.clone(),
            creator: admin.clone(),
        };
        storage::save_template(env, &template);
        events::template_registered(env, template_id, &metadata_uri, admin);
    }
    Ok(())
}

/// Registers a batch of templates, each with its metadata attributes.
/// Every item (including its metadata) is validated before any write.
pub fn register_templates_with_meta(
    env: &Env,
    admin: &Address,
    items: &Vec<(u32, String, TemplateMeta)>,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let count = items.len();
    if count == 0 || count > MAX_BATCH_REGISTER {
        return Err(ContractError::InvalidBatchSize);
    }
    let mut seen: Vec<u32> = Vec::new(env);
    for (template_id, metadata_uri, meta) in items.iter() {
        validation::require_valid_template_id(template_id)?;
        validation::require_valid_metadata_uri(&metadata_uri)?;
        validate_template_meta(&meta)?;
        if seen.contains(template_id) || storage::get_template(env, template_id).is_some() {
            return Err(ContractError::TemplateAlreadyExists);
        }
        seen.push_back(template_id);
    }
    if storage::get_template_list(env).len() + count > MAX_TEMPLATES {
        return Err(ContractError::TemplateLimitReached);
    }

    for (template_id, metadata_uri, meta) in items.iter() {
        let template = Template {
            template_id,
            metadata_uri: metadata_uri.clone(),
            creator: admin.clone(),
        };
        storage::save_template(env, &template);
        storage::set_template_meta(env, template_id, &meta);
        index_template_category(env, &meta.category, template_id);
        events::template_registered(env, template_id, &metadata_uri, admin);
        events::template_meta_set(env, template_id, &meta);
    }
    Ok(())
}

pub fn get_template(env: &Env, template_id: u32) -> Result<Template, ContractError> {
    validation::require_valid_template_id(template_id)?;
    storage::get_template(env, template_id).ok_or(ContractError::TemplateNotFound)
}

pub fn list_templates(env: &Env) -> Vec<u32> {
    storage::get_template_list(env)
}

/// Returns up to `MAX_TEMPLATE_PAGE_SIZE` templates starting at `start`.
pub fn list_templates_page(env: &Env, start: u32, limit: u32) -> Vec<Template> {
    let ids = storage::get_template_list(env);
    let mut out = Vec::new(env);
    if start >= ids.len() || limit == 0 {
        return out;
    }
    let cap = limit.min(MAX_TEMPLATE_PAGE_SIZE);
    let mut i = start;
    while i < ids.len() && out.len() < cap {
        if let Some(id) = ids.get(i) {
            if let Some(template) = storage::get_template(env, id) {
                out.push_back(template);
            }
        }
        i = i.saturating_add(1);
    }
    out
}

/// Templates are always allowed once registered; retained as an extension point.
pub fn require_template_allowed(env: &Env, template_id: u32) -> Result<(), ContractError> {
    storage::get_template(env, template_id).ok_or(ContractError::TemplateNotFound)?;
    Ok(())
}

/// The current schema supports every registered template.
pub fn require_schema_supported(_env: &Env, _template_id: u32) -> Result<(), ContractError> {
    Ok(())
}

/// Keeps the owner's template selection and the global usage counters in sync
/// with a freshly minted portfolio.
pub fn sync_user_template_usage(env: &Env, owner: &Address, template_id: u32) {
    let previous = storage::get_user_template(env, owner);
    if previous == Some(template_id) {
        return;
    }
    storage::set_user_template(env, owner, template_id);
    if let Some(old_id) = previous {
        storage::decrement_template_usage(env, old_id);
    }
    storage::increment_template_usage(env, template_id);
}

/// Validated, side-effect-free description of a user template assignment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetUserTemplatePlan {
    pub owner: Address,
    pub template_id: u32,
    /// Template the owner had selected before this change, if any.
    pub previous_template: Option<u32>,
    /// Existing portfolio to keep in sync, if the owner has minted one.
    pub portfolio: Option<PortfolioNFT>,
    /// `true` when the owner already had `template_id` selected. A no-op plan
    /// must not write anything and must not emit `tmpl_set`.
    pub no_op: bool,
}

/// Pure validation phase: checks auth and state, performs no writes.
///
/// This function must only read from storage. It never calls a
/// `storage::*set*`, `storage::save_*` or `storage::remove_*` helper; every
/// mutation (user template, usage counters, portfolio sync) happens in
/// [`apply_set_user_template`]. Keeping planning read-only means callers such
/// as `claim_and_mint` can plan and then abort without corrupting
/// `TemplateUsage`.
///
/// Auth decision for the re-select case: `require_owner` runs *before* the
/// no-op check, so re-selecting the current template still requires the
/// owner's authorization. This keeps the auth surface uniform (every call to
/// `set_user_template` authenticates the owner) and avoids leaking whether a
/// template is already selected to an unauthenticated caller.
pub fn plan_set_user_template(
    env: &Env,
    owner: &Address,
    template_id: u32,
) -> Result<SetUserTemplatePlan, ContractError> {
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }
    identity_map::get_identity(env, owner)?;
    validation::require_valid_template_id(template_id)?;
    storage::get_template(env, template_id).ok_or(ContractError::TemplateNotFound)?;

    // Enforce the template's declared schema compatibility window against the
    // portfolio's declared schema version before allowing a switch.
    if let Some(nft) = storage::load_portfolio(env, owner) {
        require_schema_compatible(env, template_id, nft.schema_version)?;
    }

    let previous_template = storage::get_user_template(env, owner);
    if previous_template == Some(template_id) {
        return Ok(SetUserTemplatePlan {
            owner: owner.clone(),
            template_id,
            previous_template,
            portfolio: None,
            no_op: true,
        });
    }

    // A minted portfolio always renders with the owner's current template.
    let portfolio = storage::load_portfolio(env, owner).map(|mut nft| {
        nft.template_id = template_id;
        nft
    });

    Ok(SetUserTemplatePlan {
        owner: owner.clone(),
        template_id,
        previous_template,
        portfolio,
        no_op: false,
    })
}

/// Write phase: applies a plan and emits its events.
///
/// Performs every storage mutation for a template switch: the user template,
/// the saturating usage counter adjustments (decrement the old ID, increment
/// the new one), the portfolio `template_id` sync and, when wired, the
/// royalty charge. `tmpl_set` is emitted exactly once per effective change and
/// never for a no-op re-select.
pub fn apply_set_user_template(env: &Env, plan: &SetUserTemplatePlan) {
    if plan.no_op {
        return;
    }

    storage::set_user_template(env, &plan.owner, plan.template_id);

    // Usage counters are sharded per owner so concurrent template switches do
    // not contend on a single shared `TemplateUsage(id)` entry. Reads sum
    // across shards; writes only touch the caller's own shard.
    if let Some(old_id) = plan.previous_template {
        storage::decrement_template_usage(env, old_id, &plan.owner);
    }
    storage::increment_template_usage(env, plan.template_id, &plan.owner);

    if let Some(nft) = &plan.portfolio {
        storage::save_portfolio(env, nft);
    }

    events::template_assigned(env, &plan.owner, plan.template_id);
}

pub fn set_user_template(
    env: &Env,
    owner: &Address,
    template_id: u32,
) -> Result<(), ContractError> {
    let plan = plan_set_user_template(env, owner, template_id)?;
    apply_set_user_template(env, &plan);
    Ok(())
}

pub fn submit_template(
    env: &Env,
    designer: &Address,
    metadata_uri: &String,
) -> Result<u32, ContractError> {
    designer.require_auth();
    require_not_blocked(env, &[designer])?;
    validation::require_valid_metadata_uri(metadata_uri)?;
    let mut pending = storage::get_pending_template_submissions(env);
    if pending.len() >= MAX_PENDING_TEMPLATE_SUBMISSIONS {
        return Err(ContractError::SubmissionQueueFull);
    }
    let submission_id = storage::next_template_submission_id(env);
    storage::save_template_submission(
        env,
        submission_id,
        &TemplateSubmission {
            designer: designer.clone(),
            metadata_uri: metadata_uri.clone(),
        },
    );
    pending.push_back(submission_id);
    storage::save_pending_template_submissions(env, &pending);
    events::template_submitted(env, submission_id, designer, metadata_uri);
    Ok(submission_id)
}

pub fn approve_submission(
    env: &Env,
    admin: &Address,
    submission_id: u32,
    template_id: u32,
) -> Result<(), ContractError> {
    approve_submission_with_meta(env, admin, submission_id, template_id, None)
}

/// Approval flow with optional metadata attributes. When `meta` is provided it
/// is validated before any write, stored under the template's meta key, added
/// to the per-category index and announced via `tmpl_meta`.
pub fn approve_submission_with_meta(
    env: &Env,
    admin: &Address,
    submission_id: u32,
    template_id: u32,
    meta: Option<TemplateMeta>,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_template_submissions(env);
    if !pending.contains(submission_id) {
        return Err(ContractError::SubmissionNotFound);
    }
    let submission = storage::get_template_submission(env, submission_id)
        .ok_or(ContractError::SubmissionNotFound)?;

    // Registration performs all template-ID and URI validation.
    validation::require_valid_template_id(template_id)?;
    validation::require_valid_metadata_uri(&submission.metadata_uri)?;
    if storage::get_template(env, template_id).is_some() {
        return Err(ContractError::TemplateAlreadyExists);
    }
    let list = storage::get_template_list(env);
    if list.len() >= MAX_TEMPLATES {
        return Err(ContractError::TemplateLimitReached);
    }
    if let Some(meta) = &meta {
        validate_template_meta(meta)?;
    }
    let template = Template {
        template_id,
        metadata_uri: submission.metadata_uri.clone(),
        creator: admin.clone(),
    };
    storage::save_template_with_list(env, &template, list);
    events::template_registered(
        env,
        template_id,
        &submission.metadata_uri,
        admin,
    );
    if let Some(meta) = &meta {
        storage::set_template_meta(env, template_id, meta);
        index_template_category(env, &meta.category, template_id);
        events::template_meta_set(env, template_id, meta);
    }
    storage::set_template_designer(env, template_id, &submission.designer);
    remove_pending_submission(env, submission_id);
    storage::remove_template_submission(env, submission_id);
    events::template_submission_approved(env, admin, submission_id, template_id);
    Ok(())
}

pub fn reject_submission(
    env: &Env,
    admin: &Address,
    submission_id: u32,
    reason_code: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_template_submissions(env);
    if !pending.contains(submission_id) {
        return Err(ContractError::SubmissionNotFound);
    }
    remove_pending_submission(env, submission_id);
    storage::remove_template_submission(env, submission_id);
    events::template_submission_rejected(env, admin, submission_id, reason_code);
    Ok(())
}

/// Enforces schema compatibility for a mint against the template's declared
/// `min_schema..=max_schema` window. Callers pass the schema version the
/// portfolio will declare.
pub fn require_mint_schema_compatible(
    env: &Env,
    template_id: u32,
    schema_version: u32,
) -> Result<(), ContractError> {
    require_schema_compatible(env, template_id, schema_version)
}

fn remove_pending_submission(env: &Env, submission_id: u32) {
    let pending = storage::get_pending_template_submissions(env);
    let mut remaining = Vec::new(env);
    for id in pending.iter() {
        if id != submission_id {
            remaining.push_back(id);
        }
    }
    storage::save_pending_template_submissions(env, &remaining);
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    use crate::constants::{MAX_TEMPLATES, TEMPLATE_PAGE_SIZE};
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::Env;

    /// Network limits used by the worst-case budget assertions. These mirror
    /// the Stellar network resource limits; a read must stay at least 30%
    /// below each of them at maximum fill.
    const MAX_CPU_INSN: u64 = 100_000_000;
    const MAX_MEMORY_BYTES: u64 = 40 * 1024 * 1024;
    const MAX_READ_ENTRIES: u64 = 40;
    const MAX_READ_BYTES: u64 = 200_000;
    const MARGIN_PERCENT: u64 = 30;

    fn assert_within_budget(label: &str, used: u64, limit: u64) {
        let allowed = limit - (limit * MARGIN_PERCENT / 100);
        assert!(
            used <= allowed,
            "{label}: used {used} exceeds {allowed} (limit {limit} with {MARGIN_PERCENT}% margin)"
        );
    }

    fn fill_templates(env: &Env, count: u32) {
        let admin = Address::generate(env);
        let mut list = Vec::new(env);
        for id in 1..=count {
            let uri = String::from_str(env, "ipfs://template-metadata-uri");
            let template = Template {
                template_id: id,
                metadata_uri: uri,
                creator: admin.clone(),
            };
            storage::save_template(env, &template);
            list.push_back(id);
        }
        storage::save_template_list(env, &list);
    }

    #[test]
    fn list_templates_page_at_max_fill_stays_within_budget() {
        let env = Env::default();
        fill_templates(&env, MAX_TEMPLATES);

        env.cost_estimate().budget().reset_unlimited();
        let page = list_templates_page(&env, 0, TEMPLATE_PAGE_SIZE);
        assert_eq!(page.len(), TEMPLATE_PAGE_SIZE);

        let budget = env.cost_estimate().budget();
        assert_within_budget("list_templates_page cpu", budget.cpu_instruction_cost(), MAX_CPU_INSN);
        assert_within_budget("list_templates_page memory", budget.memory_bytes_cost(), MAX_MEMORY_BYTES);
        assert_within_budget("list_templates_page read entries", budget.read_entries(), MAX_READ_ENTRIES);
        assert_within_budget("list_templates_page read bytes", budget.read_bytes(), MAX_READ_BYTES);
    }

    #[test]
    fn list_templates_at_max_fill_stays_within_budget() {
        let env = Env::default();
        fill_templates(&env, MAX_TEMPLATES);

        env.cost_estimate().budget().reset_unlimited();
        let ids = list_templates(&env);
        assert_eq!(ids.len(), MAX_TEMPLATES);

        let budget = env.cost_estimate().budget();
        assert_within_budget("list_templates cpu", budget.cpu_instruction_cost(), MAX_CPU_INSN);
        assert_within_budget("list_templates memory", budget.memory_bytes_cost(), MAX_MEMORY_BYTES);
        assert_within_budget("list_templates read entries", budget.read_entries(), MAX_READ_ENTRIES);
        assert_within_budget("list_templates read bytes", budget.read_bytes(), MAX_READ_BYTES);
    }
}
