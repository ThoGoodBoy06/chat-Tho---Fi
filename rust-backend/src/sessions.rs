use super::*;
use axum::routing::{delete, post};
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/ai/chat/sessions", get(list))
        .route("/api/ai/chat/session/new", post(new))
        .route("/api/ai/chat/session/{id}", delete(remove))
        .route("/api/ai/chat/sessions/all", delete(clear))
        .route("/api/ai/chat/history", get(history).delete(reset))
}
#[derive(Deserialize)]
struct Selection {
    #[serde(rename = "conversationId")]
    id: Option<String>,
}
type Shared = State<Arc<App>>;
async fn history(State(a): Shared, h: HeaderMap, Query(q): Query<Selection>) -> Response {
    execute(&a, h, "history", q.id).await.unwrap_or_else(fail)
}
async fn reset(State(a): Shared, h: HeaderMap, Query(q): Query<Selection>) -> Response {
    execute(&a, h, "reset", q.id).await.unwrap_or_else(fail)
}
async fn remove(State(a): Shared, h: HeaderMap, Path(id): Path<String>) -> Response {
    execute(&a, h, "remove", Some(id))
        .await
        .unwrap_or_else(fail)
}
async fn clear(State(a): Shared, h: HeaderMap) -> Response {
    execute(&a, h, "clear", None).await.unwrap_or_else(fail)
}
async fn new(State(a): Shared, h: HeaderMap) -> Response {
    execute(&a, h, "new", None).await.unwrap_or_else(fail)
}
async fn list(State(a): Shared, h: HeaderMap) -> Response {
    execute(&a, h, "list", None).await.unwrap_or_else(fail)
}
pub(super) async fn execute(
    a: &App,
    h: HeaderMap,
    op: &str,
    selection: Option<String>,
) -> R<Response> {
    let user = account::get(&account::identity(a, &h).await?, "id");
    let mut tx = a.pool.begin().await.map_err(db)?;
    sqlx::query(r#"SELECT id FROM "Users" WHERE id=$1 FOR UPDATE"#)
        .bind(&user)
        .persistent(false)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    if matches!(op, "new" | "list") {
        sqlx::query(r#"DELETE FROM "Conversations" c WHERE type='ai' AND "createdBy"=$1 AND ($2 OR "createdAt"<now()-interval '5 minutes')
 AND NOT EXISTS(SELECT 1 FROM "Messages" WHERE "conversationId"=c.id)"#).bind(&user).bind(op=="new").persistent(false).execute(&mut *tx).await.map_err(db)?;
    }
    if op == "list" {
        let rows=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',c.id,'name',coalesce(c.name,'Cuộc trò chuyện mới'),
 'createdAt',c."createdAt" AT TIME ZONE 'UTC','lastActive',coalesce(m."createdAt",c."createdAt") AT TIME ZONE 'UTC',
 'lastMessage',coalesce(m.content,''),'messageCount',(SELECT count(*) FROM "Messages" WHERE "conversationId"=c.id))
 FROM "Conversations" c LEFT JOIN LATERAL (SELECT content,"createdAt" FROM "Messages" WHERE "conversationId"=c.id ORDER BY "createdAt" DESC LIMIT 1) m ON true
 WHERE c.type='ai' AND c."createdBy"=$1 ORDER BY coalesce(m."createdAt",c."createdAt") DESC"#).bind(&user).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        return Ok(ok(json!({"success":true,"sessions":rows})));
    }
    if op == "clear" || op == "remove" {
        sqlx::query(r#"DELETE FROM "Messages" m USING "Conversations" c WHERE c.type='ai' AND c."createdBy"=$1 AND ($2 IS NULL OR c.id=$2) AND m."conversationId"=c.id"#).bind(&user).bind(&selection).persistent(false).execute(&mut *tx).await.map_err(db)?;
        let n=sqlx::query(r#"DELETE FROM "Conversations" WHERE type='ai' AND "createdBy"=$1 AND ($2 IS NULL OR id=$2)"#).bind(&user).bind(&selection).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
        if op == "remove" && n == 0 {
            return Err(StatusCode::NOT_FOUND);
        }
        tx.commit().await.map_err(db)?;
        return Ok(ok(
            json!({"success":true,"message":"Đã xoá cuộc trò chuyện."}),
        ));
    }
    let mut session = if op == "new" {
        None
    } else {
        sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',c.id,'name',c.name) FROM "Conversations" c WHERE type='ai' AND "createdBy"=$1 AND ($2 IS NULL OR c.id=$2)
 ORDER BY (SELECT max("createdAt") FROM "Messages" WHERE "conversationId"=c.id) DESC NULLS LAST,c."createdAt" DESC LIMIT 1"#).bind(&user).bind(&selection).persistent(false).fetch_optional(&mut *tx).await.map_err(db)?
    };
    if session.is_none() {
        if selection.is_some() {
            return Err(StatusCode::NOT_FOUND);
        }
        session=Some(sqlx::query_scalar::<_,Value>(r#"INSERT INTO "Conversations"(id,type,"createdBy",name) VALUES($1,'ai',$2,'Cuộc trò chuyện mới') RETURNING json_build_object('id',id,'name',name,'createdAt',"createdAt" AT TIME ZONE 'UTC','lastActive',"createdAt" AT TIME ZONE 'UTC','lastMessage','','messageCount',0)"#).bind(uuid::Uuid::new_v4().to_string()).bind(user).persistent(false).fetch_one(&mut *tx).await.map_err(db)?);
    }
    let session = session.unwrap();
    let room = account::get(&session, "id");
    let result = match op {
        "new" => json!({"success":true,"session":session}),
        "reset" => {
            sqlx::query(r#"DELETE FROM "Messages" WHERE "conversationId"=$1"#)
                .bind(room)
                .persistent(false)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            json!({"success":true,"message":"Đã xoá lịch sử trò chuyện."})
        }
        _ => {
            let messages=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('role',CASE WHEN "senderId" IS NULL THEN 'model' ELSE 'user' END,'content',content,'createdAt',"createdAt" AT TIME ZONE 'UTC') FROM "Messages" WHERE "conversationId"=$1 ORDER BY "createdAt""#).bind(&room).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
            json!({"success":true,"conversationId":room,"conversationName":session["name"],"messages":messages})
        }
    };
    tx.commit().await.map_err(db)?;
    Ok(ok(result))
}
