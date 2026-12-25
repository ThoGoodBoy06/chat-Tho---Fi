use super::*;
use account::get as field;
use axum::{routing::post, Extension};
use socketioxide::SocketIo;
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/chat/group/{operation}", post(group))
        .layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024))
}
async fn group(
    State(a): State<Arc<App>>,
    h: HeaderMap,
    Path(op): Path<String>,
    Extension(io): Extension<SocketIo>,
    Json(v): Json<Value>,
) -> Response {
    execute(&a, h, &op, &io, v).await.unwrap_or_else(fail)
}
async fn execute(a: &App, h: HeaderMap, op: &str, io: &SocketIo, v: Value) -> R<Response> {
    let u = account::identity(a, &h).await?;
    let me = field(&u, "id");
    let actor = field(&u, "fullName");
    let create = op == "create";
    let room = if create {
        id()
    } else {
        field(&v, "conversationId")
    };
    let target = field(&v, "targetUserId");
    let name = field(&v, "groupName");
    let role = field(&v, "newRole").to_lowercase();
    let invalid = StatusCode::BAD_REQUEST;
    let mut tx = a.pool.begin().await.map_err(db)?;
    if create {
        sqlx::query(r#"INSERT INTO "Conversations"(id,name,type,"createdBy") VALUES($1,nullif($2,''),'group',$3)"#).bind(&room).bind(&name).bind(&me).persistent(false).execute(&mut *tx).await.map_err(db)?;
        sqlx::query(r#"INSERT INTO "ConversationMembers"(id,"conversationId","userId",role) VALUES($1,$2,$3,'admin')"#).bind(id()).bind(&room).bind(&me).persistent(false).execute(&mut *tx).await.map_err(db)?;
    }
    let current = sqlx::query_scalar::<_, Value>(
        r#"SELECT to_jsonb(c) FROM "Conversations" c WHERE id=$1 AND type='group' FOR UPDATE"#,
    )
    .bind(&room)
    .persistent(false)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let members=sqlx::query_as::<_,(String,Option<String>)>(r#"SELECT "userId",role FROM "ConversationMembers" WHERE "conversationId"=$1 AND "userId" IS NOT NULL"#).bind(&room).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
    let mut ids: Vec<String> = members.iter().map(|(id, _)| id.clone()).collect();
    let admin = members
        .iter()
        .any(|(id, role)| id == &me && role.as_deref() == Some("admin"));
    if !ids.contains(&me) || (!admin && matches!(op, "role" | "kick" | "dissolve")) {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut changed = vec![];
    let mut result = json!({"success":true,"conversationId":room,"targetUserId":target,"userId":target,"newRole":role,"groupName":current["name"]});
    let (event, text) = match op {
        "create" | "add" => {
            for item in v["userIds"].as_array().ok_or(invalid)? {
                let new = item.as_str().ok_or(invalid)?.to_owned();
                if ids.contains(&new) {
                    continue;
                }
                let n=sqlx::query(r#"INSERT INTO "ConversationMembers"(id,"conversationId","userId",role) SELECT $1,$2,id,'member' FROM "Users" WHERE id=$3"#).bind(id()).bind(&room).bind(&new).persistent(false).execute(&mut *tx).await.map_err(db)?.rows_affected();
                if n == 0 {
                    return Err(StatusCode::NOT_FOUND);
                }
                changed.push(new.clone());
                ids.push(new);
            }
            if changed.is_empty() {
                return Err(invalid);
            }
            result["userIds"] = json!(changed);
            result["conversation"] = current.clone();
            if create {
                ("group:created", format!("{actor} đã tạo nhóm {name}"))
            } else {
                (
                    "group:member_added",
                    format!("{actor} đã thêm thành viên vào nhóm"),
                )
            }
        }
        "role" | "kick" => {
            if target == me || !ids.contains(&target) {
                return Err(invalid);
            }
            let label = sqlx::query_scalar::<_, Option<String>>(
                r#"SELECT "fullName" FROM "Users" WHERE id=$1"#,
            )
            .bind(&target)
            .persistent(false)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?
            .unwrap_or_default();
            if op == "kick" {
                sqlx::query(r#"DELETE FROM "ConversationMembers" WHERE "conversationId"=$1 AND "userId"=$2"#).bind(&room).bind(&target).persistent(false).execute(&mut *tx).await.map_err(db)?;
                ids.retain(|id| id != &target);
                changed.push(target.clone());
                (
                    "group:member_kicked",
                    format!("{actor} đã xóa {label} khỏi nhóm"),
                )
            } else {
                if !matches!(role.as_str(), "admin" | "member") {
                    return Err(invalid);
                }
                sqlx::query(r#"UPDATE "ConversationMembers" SET role=$3 WHERE "conversationId"=$1 AND "userId"=$2"#).bind(&room).bind(&target).bind(&role).persistent(false).execute(&mut *tx).await.map_err(db)?;
                (
                    "group:role_changed",
                    format!("{actor} đã thay đổi quyền của {label}"),
                )
            }
        }
        "avatar" | "rename" => {
            let (sql, key, value, event, text) = if op == "rename" {
                (
                    r#"UPDATE "Conversations" SET name=$2 WHERE id=$1"#,
                    "groupName",
                    name.clone(),
                    "group:renamed",
                    format!("{actor} đã đổi tên nhóm thành {name}"),
                )
            } else {
                (
                    r#"UPDATE "Conversations" SET avatar=$2 WHERE id=$1"#,
                    "avatar",
                    field(&v, "avatar"),
                    "group:avatar_changed",
                    format!("{actor} đã thay đổi ảnh đại diện nhóm"),
                )
            };
            if value.is_empty() {
                return Err(invalid);
            }
            sqlx::query(sql)
                .bind(&room)
                .bind(&value)
                .persistent(false)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            result[key] = json!(value);
            (event, text)
        }
        "dissolve" => {
            for sql in [
                r#"DELETE FROM "Messages" WHERE "conversationId"=$1"#,
                r#"DELETE FROM "ConversationMembers" WHERE "conversationId"=$1"#,
                r#"DELETE FROM "Conversations" WHERE id=$1 AND type='group'"#,
            ] {
                sqlx::query(sql)
                    .bind(&room)
                    .persistent(false)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
            }
            changed = ids.iter().filter(|x| **x != me).cloned().collect();
            ("group:dissolved", format!("{actor} đã giải tán nhóm"))
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };
    if op != "dissolve" {
        result["systemMessage"]=sqlx::query_scalar(r#"INSERT INTO "Messages" AS m (id,"conversationId","senderId",type,content) VALUES($1,$2,$3,'system',$4) RETURNING to_jsonb(m)"#).bind(id()).bind(&room).bind(&me).bind(&text).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
    }
    let mut notices = vec![];
    for peer in &changed {
        let notice=sqlx::query_scalar::<_,Value>(r#"INSERT INTO "Notifications" AS n(id,"userId","senderId",type,content) VALUES($1,$2,$3,$4,$5) RETURNING to_jsonb(n)"#).bind(id()).bind(peer).bind(&me).bind(match op{"kick"=>"GROUP_KICKED","dissolve"=>"GROUP_DISSOLVED",_=>"GROUP_ADDED"}).bind(&text).persistent(false).fetch_one(&mut *tx).await.map_err(db)?;
        notices.push((peer.clone(), notice));
    }
    tx.commit().await.map_err(db)?;
    result["message"] = json!(text);
    for (peer, mut notice) in notices {
        notice["Sender"] = json!({"id":me,"fullName":actor,"avatar":u["avatar"]});
        let _ = io
            .to(peer.clone())
            .emit("new_global_notification", &notice)
            .await;
        if op != "dissolve" {
            let _ = io
                .to(peer)
                .emit(
                    if op == "kick" {
                        "group:kicked"
                    } else {
                        "group:added_to_group"
                    },
                    &result,
                )
                .await;
        }
    }
    let _ = io.to(ids.clone()).emit(event, &result).await;
    if op != "dissolve" {
        let _ = io
            .to(ids)
            .emit("receive_message", &result["systemMessage"])
            .await;
    }
    Ok(ok(result))
}
