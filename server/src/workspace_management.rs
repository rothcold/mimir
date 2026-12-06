use crate::{
    App, BAD, Input, Result, UNAUTHORIZED, field, lock, same, short_label, store, workspace_id,
};
use axum::{Extension, Json, extract::State};
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) async fn handle(State(app): State<App>, Extension(body): Input) -> Result<Json<Value>> {
    let chat = workspace_id(field(&body, "chat", 36)?)?;
    let turn = field(&body, "turn", 36)?;
    let capability = body["capability"]
        .as_str()
        .and_then(|v| Uuid::try_parse(v).ok())
        .ok_or(UNAUTHORIZED)?;
    let mut db = lock(&app.db);
    if !lock(&app.workspace_claims)
        .get(turn)
        .is_some_and(|expected| same(expected.as_bytes(), capability.as_bytes()))
        || !store::is_live_turn(&db, chat, turn)?
    {
        return Err(UNAUTHORIZED);
    }
    let args = &body["action"];
    let target = || workspace_id(field(args, "target_id", 36)?);
    let name = || short_label(field(args, "name", 80)?);
    Ok(Json(match field(args, "operation", 32)? {
        "list" => store::archive::active_directory(&db)?,
        "list_categories" | "list_threads" => store::archive::workspace_page(
            &db,
            serde_json::from_value(args.clone()).map_err(|_| BAD)?,
        )?,
        "create_category" => store::category(&mut db, name()?)?,
        "rename_category" => {
            let id = target()?;
            store::archive::rename_category(&db, id, name()?)?;
            json!({"id": id})
        }
        "archive_category" => {
            let id = target()?;
            store::archive::set_category_archived(&db, id, true)?;
            json!({"id": id})
        }
        "create_thread" => json!({"id": store::create_empty_thread(&mut db, target()?, name()?)?}),
        "rename_thread" => {
            let id = target()?;
            store::rename(&mut db, id, name()?)?;
            json!({"id": id})
        }
        "archive_thread" => {
            let id = target()?;
            store::archive::set_thread_archived(&db, id, true)?;
            json!({"id": id})
        }
        _ => return Err(BAD),
    }))
}
