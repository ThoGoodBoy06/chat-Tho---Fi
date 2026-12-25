use super::*;
pub async fn list(State(a): State<Arc<App>>, h: HeaderMap) -> Response {
    let u = match account::identity(&a, &h).await {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let id = account::get(&u, "id");
    let result = sqlx::query_scalar::<_, Value>(include_str!("inbox.sql"))
        .bind(&id)
        .persistent(false)
        .fetch_all(&a.pool)
        .await;
    let mut rooms = match result {
        Ok(r) => r,
        Err(e) => return fail(db(e)),
    };
    let mut seen = std::collections::HashSet::new();
    rooms.retain(|r| {
        let c = &r["Conversations"];
        if c["type"] != "private" {
            return true;
        }
        let partner = c["ConversationMembers"].as_array().and_then(|m| {
            m.iter()
                .filter_map(|u| u["userId"].as_str())
                .find(|x| *x != id)
        });
        partner.is_none_or(|p| seen.insert(p.to_owned()))
    });
    ok(json!({"success":true,"data":rooms}))
}
pub async fn history(a: &App, room: String, user: String, args: Args) -> R<Response> {
    if args.before.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let result = sqlx::query_scalar::<_, Value>(include_str!("history.sql"))
        .bind(room)
        .bind(user)
        .bind(args.before)
        .bind(args.limit.unwrap_or(50).clamp(1, 100))
        .persistent(false)
        .fetch_optional(&a.pool)
        .await
        .map_err(db)?;
    Ok(ok(result.ok_or(StatusCode::NOT_FOUND)?))
}
