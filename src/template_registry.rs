use soroban_sdk::{symbol_short, Address, BytesN, Env, String, Vec};

use crate::access_control::{require_admin, require_not_blocked, require_owner};
use crate::constants::{
    MAX_BATCH_REGISTER, MAX_PENDING_TEMPLATE_SUBMISSIONS, MAX_TEMPLATE_PAGE_SIZE, MAX_TEMPLATES,
};
use crate::errors::ContractError;
use crate::events;
use crate::identity_map;
use crate::storage;
use crate::types::{PortfolioNFT, Template, TemplateSubmission};
use crate::validation;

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

fn apply_register_plan(env: &Env, plan: &RegisterTemplatePlan, metadata_uri: &String, admin: &Address) {
    let list = storage::get_template_list(env);
    storage::save_template_with_list(env, &plan.template, list);
    events::template_registered(env, plan.template.template_id, metadata_uri, admin);
}

pub fn register_template(
    env: &Env,
    admin: &Address,
    template_id: u32,
    metadata_uri: &String,
) -> Result<(), ContractError> {
    let plan = plan_register_template(env, admin, template_id, metadata_uri)?;
    apply_register_plan(env, &plan, metadata_uri, admin);
    Ok(())
}

/// Registers a template together with its content hash and emits both
/// `tmpl_reg` and `tmpl_hash`.
pub fn register_template_with_hash(
    env: &Env,
    admin: &Address,
    template_id: u32,
    metadata_uri: &String,
    content_sha256: &BytesN<32>,
) -> Result<(), ContractError> {
    let plan = plan_register_template(env, admin, template_id, metadata_uri)?;
    apply_register_plan(env, &plan, metadata_uri, admin);
    storage::set_template_hash(env, template_id, content_sha256);
    events::template_hash_registered(env, template_id, content_sha256);
    Ok(())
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

    if let Some(old_id) = plan.previous_template {
        let old_usage = storage::get_template_usage(env, old_id);
        storage::set_template_usage(env, old_id, old_usage.saturating_sub(1));
    }
    let new_usage = storage::get_template_usage(env, plan.template_id);
    storage::set_template_usage(env, plan.template_id, new_usage.saturating_add(1));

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
    require_admin(env, admin)?;
    let pending = storage::get_pending_template_submissions(env);
    if !pending.contains(submission_id) {
        return Err(ContractError::SubmissionNotFound);
    }
    let submission =
        storage::get_template_submission(env, submission_id).ok_or(ContractError::SubmissionNotFound)?;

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
