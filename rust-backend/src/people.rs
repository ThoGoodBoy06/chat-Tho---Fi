use super::*;
use axum::routing::{patch, put};
use unicode_normalization::UnicodeNormalization;
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/users/friends", get(friends))
        .route("/api/users/search", get(search))
        .route("/api/users/friend-requests", get(requests))
        .route("/api/users/notifications", get(notifications))
        .route("/api/users/notifications/read-all", patch(read_all))
        .route("/api/users/notifications/{id}/read", patch(read_one))
        .route("/api/users/change-password", put(change).post(change))
        .route("/api/users/{id}", get(profile))
        .route("/api/users/{id}/profile", get(details))
        .route("/api/chat/group/{id}/members", get(members))
}
type Shared = State<Arc<App>>;
async fn who(a: &App, h: &HeaderMap) -> R<String> {
    Ok(account::get(&account::identity(a, h).await?, "id"))
}
pub(super) fn clean(s: &str) -> String {
    s.nfd()
        .filter(|c| !matches!(*c, '\u{300}'..='\u{36f}'))
        .collect::<String>()
        .to_lowercase()
        .replace('đ', "d")
}
fn score(v: &Value, raw: &str, q: &str) -> i32 {
    let n = clean(&account::get(v, "fullName"));
    let u = clean(&account::get(v, "username"));
    let partial = q.chars().count() >= 2;
    1000 * i32::from(n.starts_with(q))
        + 500 * i32::from(n.split_whitespace().any(|w| w.starts_with(q)))
        + 300 * i32::from(u.starts_with(q))
        + 100 * i32::from(partial && n.contains(q))
        + 50 * i32::from(partial && u.contains(q))
        + 40 * i32::from(
            account::get(v, "phone").contains(raw)
                || account::get(v, "email")
                    .to_lowercase()
                    .contains(&raw.to_lowercase()),
        )
}
async fn people(a: &App, h: HeaderMap, keyword: Option<String>) -> R<Response> {
    let me = who(a, &h).await?;
    let mut rows = sqlx::query_scalar::<_, Value>(include_str!("people.sql"))
        .bind(&me)
        .bind(keyword.is_none())
        .persistent(false)
        .fetch_all(&a.pool)
        .await
        .map_err(db)?;
    if let Some(raw) = keyword {
        let raw = raw.trim();
        let q = clean(raw);
        let mut ranked = Vec::new();
        for mut v in rows {
            v.as_object_mut().unwrap().remove("lastActive");
            let rank = if raw.is_empty() {
                i32::from(v["id"] != me)
            } else {
                score(&v, raw, &q)
            };
            if rank > 0 {
                ranked.push((rank, v));
            }
        }
        if !raw.is_empty() {
            ranked.sort_by_cached_key(|(s, v)| (-*s, clean(&account::get(v, "fullName"))));
        }
        rows = ranked.into_iter().map(|(_, v)| v).collect();
    }
    Ok(ok(json!({"success":true,"data":rows})))
}
async fn friends(State(a): Shared, h: HeaderMap) -> Response {
    people(&a, h, None).await.unwrap_or_else(fail)
}
async fn search(State(a): Shared, h: HeaderMap, Query(q): Query<Args>) -> Response {
    people(&a, h, Some(q.q.unwrap_or_default()))
        .await
        .unwrap_or_else(fail)
}
async fn list(a: &App, h: HeaderMap, sql: &str) -> R<Response> {
    let me = who(a, &h).await?;
    let rows = sqlx::query_scalar::<_, Value>(sql)
        .bind(me)
        .persistent(false)
        .fetch_all(&a.pool)
        .await
        .map_err(db)?;
    Ok(ok(json!({"success":true,"data":rows})))
}
async fn requests(State(a): Shared, h: HeaderMap) -> Response {
    list(&a,h,r#"SELECT json_build_object('id',r.id,'createdAt',r."createdAt" AT TIME ZONE 'UTC','requester',
 json_build_object('id',u.id,'fullName',u."fullName",'username',u.username,'bio',u.bio,'isOnline',u."isOnline",'avatar','/api/users/'||u.id||'/avatar'))
 FROM "FriendRequests" r JOIN "Users" u ON r."requesterId"=u.id
 WHERE r."receiverId"=$1 AND r.status='PENDING' ORDER BY r."createdAt" DESC"#).await.unwrap_or_else(fail)
}
async fn notifications(State(a): Shared, h: HeaderMap) -> Response {
    list(&a,h,r#"SELECT to_jsonb(n)||jsonb_build_object('createdAt',n."createdAt" AT TIME ZONE 'UTC','Sender',
 json_build_object('id',u.id,'fullName',u."fullName",'avatar','/api/users/'||u.id||'/avatar'))
 FROM "Notifications" n JOIN "Users" u ON u.id=n."senderId" WHERE n."userId"=$1 ORDER BY n."createdAt" DESC"#).await.unwrap_or_else(fail)
}
async fn mark(a: &App, h: HeaderMap, id: Option<String>) -> R<Response> {
    let me = who(a, &h).await?;
    let count=sqlx::query(r#"UPDATE "Notifications" SET "isRead"=true WHERE "userId"=$1 AND (id=$2 OR ($2 IS NULL AND NOT "isRead"))"#).bind(me).bind(&id).persistent(false).execute(&a.pool).await.map_err(db)?.rows_affected();
    if id.is_some() && count == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(ok(json!({"success":true})))
}
async fn read_all(State(a): Shared, h: HeaderMap) -> Response {
    mark(&a, h, None).await.unwrap_or_else(fail)
}
async fn read_one(State(a): Shared, h: HeaderMap, Path(id): Path<String>) -> Response {
    mark(&a, h, Some(id)).await.unwrap_or_else(fail)
}
async fn user(a: &App, h: HeaderMap, id: String, extra: bool) -> R<Response> {
    who(a, &h).await?;
    if id == "null" || id == "undefined" {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut v=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('id',id,'name',"fullName",'bio',coalesce(nullif(bio,''),'Chưa có tiểu sử'),
 'status',CASE WHEN "isOnline" THEN 'online' ELSE 'offline' END,'lastActive',"lastActive" AT TIME ZONE 'UTC') FROM "Users" WHERE id=$1"#).bind(&id).persistent(false).fetch_optional(&a.pool).await.map_err(db)?.ok_or(StatusCode::NOT_FOUND)?;
    v[if extra {
        "profileAvatarUrl"
    } else {
        "avatarUrl"
    }] = json!(format!("/api/users/{id}/avatar"));
    v[if extra {
        "coverPhotoGroupUrl"
    } else {
        "coverUrl"
    }] = json!(format!("/api/users/{id}/cover"));
    Ok(ok(v))
}
async fn profile(State(a): Shared, h: HeaderMap, Path(id): Path<String>) -> Response {
    user(&a, h, id, false).await.unwrap_or_else(fail)
}
async fn details(State(a): Shared, h: HeaderMap, Path(id): Path<String>) -> Response {
    user(&a, h, id, true).await.unwrap_or_else(fail)
}
async fn members(State(a): Shared, h: HeaderMap, Path(room): Path<String>) -> Response {
    let me = match who(&a, &h).await {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let r=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('success',true,'groupName',c.name,'myRole',mine.role,'members',
 (SELECT json_agg(json_build_object('userId',m."userId",'name',u."fullName",'role',m.role,'isOnline',u."isOnline",
 'avatar',CASE WHEN u.avatar<>'' THEN '/api/users/'||u.id||'/avatar' END) ORDER BY m."joinedAt")
 FROM "ConversationMembers" m JOIN "Users" u ON m."userId"=u.id WHERE m."conversationId"=c.id))
 FROM "Conversations" c JOIN "ConversationMembers" mine ON mine."conversationId"=c.id WHERE c.id=$1 AND mine."userId"=$2"#)
 .bind(room).bind(me).persistent(false).fetch_optional(&a.pool).await;
    match r {
        Ok(Some(v)) => ok(v),
        Ok(None) => fail(StatusCode::FORBIDDEN),
        Err(e) => fail(db(e)),
    }
}
async fn password(a: &App, h: HeaderMap, v: Value) -> R<Response> {
    let me = who(a, &h).await?;
    let old = v["oldPassword"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| v["currentPassword"].as_str())
        .unwrap_or("")
        .to_owned();
    let new = v["newPassword"].as_str().unwrap_or("");
    if old.is_empty() || new.encode_utf16().count() < 6 || new.len() > 72 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let stored = sqlx::query_scalar::<_, String>(r#"SELECT password FROM "Users" WHERE id=$1"#)
        .bind(&me)
        .persistent(false)
        .fetch_one(&a.pool)
        .await
        .map_err(db)?;
    let permit = a
        .bcrypt
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let check = stored.clone();
    if !tokio::task::spawn_blocking(move || bcrypt::verify(old, &check).unwrap_or(false))
        .await
        .unwrap_or(false)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    drop(permit);
    let hash = account::hash(a, new.into()).await?;
    let count = sqlx::query(
        r#"UPDATE "Users" SET password=$1,"updatedAt"=now() WHERE id=$2 AND password=$3"#,
    )
    .bind(hash)
    .bind(me)
    .bind(stored)
    .persistent(false)
    .execute(&a.pool)
    .await
    .map_err(db)?
    .rows_affected();
    if count != 1 {
        return Err(StatusCode::CONFLICT);
    }
    Ok(ok(
        json!({"success":true,"message":"Đổi mật khẩu thành công!"}),
    ))
}
async fn change(State(a): Shared, h: HeaderMap, Json(v): Json<Value>) -> Response {
    password(&a, h, v).await.unwrap_or_else(fail)
}
