//! Workspace metadata is an admitted owner-turn capability, not a binding permission.
use super::*;
use serde_json::json;
use wire::runtime::WorkspaceAction;

pub(super) fn apply(
    db: &mut impl Db,
    a: &Agent,
    conn: &str,
    delivery: String,
    claim: String,
    action: WorkspaceAction,
) -> Result<Answer> {
    use WorkspaceAction::*;

    let d = delivery::checked(db, a, conn, &delivery, &claim)?;
    if d.work.state != State::Accepted {
        return Err(Error::Unauthorized);
    }
    let c = conversation(db, &d.work.chat)?;
    let r = messages::round(db, &d.work.round)?;
    if !delivery::workspace_eligible(a, &c, &r, d.work.mode) {
        return Err(Error::Unauthorized);
    }
    let input: Entry = decode(
        &one(
            db,
            "SELECT payload FROM ma_entries WHERE chat=? AND round_id=? AND id=?",
            &[&c.id, &r.id, &format!("input:{}", r.id)],
        )?
        .ok_or(Error::Unauthorized)?,
    )?;
    if input.origin != Origin::Owner || input.author.is_some() || input.parent.is_some() {
        return Err(Error::Unauthorized);
    }

    match &action {
        CreateCategory { name }
        | RenameCategory { name, .. }
        | CreateThread { name, .. }
        | RenameThread { name, .. }
            if !short(name, 80) =>
        {
            return Err(INVALID);
        }
        CreateThread { target_id, name } => {
            let chat = id()?;
            messages::create(db, &chat, target_id, name.trim(), vec![a.id.clone()])?;
            return Ok(Answer::Workspace {
                result: json!({"id": chat}),
            });
        }
        RenameThread { target_id, .. } | ArchiveThread { target_id } => {
            let target = conversation(db, target_id)?;
            if target.dm.is_some() || !target.members.contains(&a.id) {
                return Err(Error::Unauthorized);
            }
        }
        RenameCategory { target_id, .. } | ArchiveCategory { target_id } => {
            // An archive changes effective visibility even for threads past the first page.
            db.check_category_membership(target_id, &a.id)?;
        }
        _ => {}
    }
    Ok(Answer::Workspace {
        result: db.workspace(action)?,
    })
}
