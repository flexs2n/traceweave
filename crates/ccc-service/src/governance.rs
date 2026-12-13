//! Team Workspaces, RBAC enforcement, and immutable audit log (Step 8 T1).

use crate::{output, AppContext, OpOutput};
use ccc_domain::*;
use ccc_storage::GovernanceStore;
use std::str::FromStr as _;

/// Enforces `actor_role >= required` and appends an immutable audit event.
pub async fn check_rbac_and_audit(
    ctx: &AppContext,
    workspace_id: Option<WorkspaceId>,
    actor: &str,
    actor_role: Role,
    required: Role,
    action: &str,
    resource: &str,
) -> Result<(), CccError> {
    let allowed = actor_role.permits(required);
    let _ = ctx
        .store
        .append_audit_event(&AuditEventRecord {
            event_id: AuditEventId::generate(),
            workspace_id,
            actor: actor.to_string(),
            role: actor_role.as_str().to_string(),
            action: action.to_string(),
            resource: resource.to_string(),
            outcome: if allowed { "allowed" } else { "denied" }.into(),
            detail_json: "{}".into(),
            created_at: now_rfc3339(),
        })
        .await;
    if allowed {
        Ok(())
    } else {
        Err(CccError::permission_denied(format!(
            "actor {actor:?} with role {:?} lacks required role {:?} for {action}",
            actor_role.as_str(),
            required.as_str()
        )))
    }
}

pub async fn workspace_create(
    ctx: &AppContext,
    name: &str,
    description: &str,
    actor: &str,
) -> Result<OpOutput, CccError> {
    if name.trim().is_empty() {
        return Err(CccError::invalid_request(
            "workspace name must not be empty",
        ));
    }
    let now = now_rfc3339();
    let rec = WorkspaceRecord {
        workspace_id: WorkspaceId::generate(),
        name: name.trim().to_string(),
        description: description.to_string(),
        created_at: now.clone(),
    };
    ctx.store.create_workspace(&rec).await?;
    ctx.store
        .upsert_member(rec.workspace_id, actor, Role::Admin, &now)
        .await?;
    let _ = ctx
        .store
        .append_audit_event(&AuditEventRecord {
            event_id: AuditEventId::generate(),
            workspace_id: Some(rec.workspace_id),
            actor: actor.to_string(),
            role: Role::Admin.as_str().into(),
            action: "workspace.create".into(),
            resource: rec.name.clone(),
            outcome: "allowed".into(),
            detail_json: "{}".into(),
            created_at: now,
        })
        .await;
    let human = format!("Created workspace {} ({})\n", rec.workspace_id, rec.name);
    output(&rec, ccc_schema::EnvelopeMeta::default(), human)
}

pub async fn workspace_list(ctx: &AppContext) -> Result<OpOutput, CccError> {
    let list = ctx.store.list_workspaces().await?;
    let mut human = String::new();
    if list.is_empty() {
        human.push_str("No workspaces configured (local single-user mode).\n");
    } else {
        for w in &list {
            human.push_str(&format!(
                "{} — {} ({})\n",
                w.workspace_id, w.name, w.description
            ));
        }
    }
    output(&list, ccc_schema::EnvelopeMeta::default(), human)
}

pub async fn audit_list(
    ctx: &AppContext,
    workspace_id: Option<&str>,
    limit: usize,
) -> Result<OpOutput, CccError> {
    let wid = workspace_id
        .map(|s| {
            WorkspaceId::from_str(s)
                .map_err(|_| CccError::invalid_request(format!("invalid workspace id {s:?}")))
        })
        .transpose()?;
    let events = ctx
        .store
        .list_audit_events(wid, limit.clamp(1, 500))
        .await?;
    let mut human = String::new();
    for e in &events {
        human.push_str(&format!(
            "{} [{}] {} ({}) -> {} on {}\n",
            e.created_at, e.outcome, e.actor, e.role, e.action, e.resource
        ));
    }
    output(&events, ccc_schema::EnvelopeMeta::default(), human)
}
