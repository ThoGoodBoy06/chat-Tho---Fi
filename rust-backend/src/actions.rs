use super::*;
use axum::{
    routing::{delete, patch, post, put},
    Extension,
};
use socketioxide::SocketIo;
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/chat/messages/{id}/pin", post(pin))
        .route("/api/chat/messages/{id}/edit", patch(edit))
        .route("/api/chat/messages/{id}/recall", put(recall).patch(recall))
        .route("/api/chat/messages/{id}/me", delete(hide))
        .route("/api/chat/messages/{id}/react", post(react))
        .route("/api/chat/messages/{id}/reactions", get(reactions))
        .route("/api/chat/conversations/{id}/read", post(read_room))
        .route("/api/chat/messages/{id}/delivered", post(delivered))
        .route("/api/chat/messages/mark-delivered", post(deliver_body))
}
macro_rules! handler {
    ($func:ident) => {
        async fn $func(
            State(a): State<Arc<App>>,
            Extension(io): Extension<SocketIo>,
            Path(id): Path<String>,
            h: HeaderMap,
            v: axum::body::Bytes,
        ) -> Response {
            let user = match account::identity(&a, &h).await {
                Ok(v) => account::get(&v, "id"),
                Err(e) => return fail(e),
            };
            action(
                &a,
                &io,
                &user,
                &id,
                stringify!($func),
                if v.is_empty() {
                    Value::Null
                } else {
                    match serde_json::from_slice(&v) {
                        Ok(v) => v,
                        Err(_) => return fail(StatusCode::BAD_REQUEST),
                    }
                },
            )
            .await
            .unwrap_or_else(fail)
        }
    };
}
handler!(pin);
handler!(edit);
handler!(recall);
handler!(hide);
handler!(react);
handler!(reactions);
handler!(read_room);
handler!(delivered);
async fn deliver_body(
    a: State<Arc<App>>,
    io: Extension<SocketIo>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Response {
    delivered(
        a,
        io,
        Path(account::get(&v, "messageId")),
        h,
        axum::body::Bytes::new(),
    )
    .await
}
fn normalize(s: &str) -> String {
    if s.contains('❤') {
        "❤️".to_owned()
    } else {
        s.trim().to_string()
    }
}
pub async fn action(
    a: &App,
    io: &SocketIo,
    user: &str,
    id: &str,
    op: &str,
    body: Value,
) -> R<Response> {
    if op == "read_room" || op == "delivered" {
        let read = op == "read_room";
        let data = if read {
            json!({"conversationId":id})
        } else {
            json!({"messageId":id})
        };
        realtime::receipt(a, io, user, &data, read).await?;
        return Ok(ok(json!({"success":true})));
    }
    let room =
        sqlx::query_scalar::<_, String>(r#"SELECT "conversationId" FROM "Messages" WHERE id=$1"#)
            .bind(id)
            .persistent(false)
            .fetch_optional(&a.pool)
            .await
            .map_err(db)?
            .ok_or(StatusCode::NOT_FOUND)?;
    let ids = realtime::recipients(a, &room, user).await?;
    let mut tx = a.pool.begin().await.map_err(db)?;
    if op == "pin" {
        sqlx::query(r#"SELECT id FROM "Conversations" WHERE id=$1 FOR UPDATE"#)
            .bind(&room)
            .persistent(false)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    let row = sqlx::query_scalar::<_, Value>(
        r#"SELECT to_jsonb(m) FROM "Messages" m WHERE id=$1 AND "conversationId"=$2 FOR UPDATE"#,
    )
    .bind(id)
    .bind(&room)
    .persistent(false)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    .ok_or(StatusCode::NOT_FOUND)?;
    if matches!(op, "recall" | "edit") && row["senderId"] != user {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut payload = json!({"messageId":id,"conversationId":room,"userId":user,"success":true});
    let mut arg = None;
    let mut reactions: serde_json::Map<String, Value> = row["reactions"]
        .as_str()
        .and_then(|r| serde_json::from_str(r).ok())
        .unwrap_or_default();
    let (event, clause) = match op {
        "reactions" => {
            let keys: Vec<_> = reactions.keys().cloned().collect();
            let data=sqlx::query_scalar::<_,Value>(r#"SELECT json_build_object('userId',u.id,'fullName',u."fullName",'displayName',CASE WHEN u.id=$1 THEN 'Bạn' ELSE coalesce(nullif(m.nickname,''),u."fullName") END,
 'nickname',m.nickname,'avatar',u.avatar,'emoji',$4::jsonb->>u.id,'isMe',u.id=$1)
 FROM "Users" u LEFT JOIN "ConversationMembers" m ON m."userId"=u.id AND m."conversationId"=$2 WHERE u.id=ANY($3)"#).bind(user).bind(&room).bind(keys).bind(json!(reactions)).persistent(false).fetch_all(&mut *tx).await.map_err(db)?;
            return Ok(ok(
                json!({"success":true,"total":data.len(),"reactions":data}),
            ));
        }
        "react" => {
            let emoji = normalize(&account::get(&body, "reaction"));
            if emoji.is_empty() || emoji.len() > 128 {
                return Err(StatusCode::BAD_REQUEST);
            }
            let remove = reactions
                .get(user)
                .and_then(Value::as_str)
                .map(normalize)
                .as_ref()
                == Some(&emoji);
            if remove {
                reactions.remove(user);
            } else {
                reactions.insert(user.into(), json!(emoji));
            }
            payload["isRemoved"] = json!(remove);
            payload["reaction"] = json!(emoji);
            payload["reactions"] = json!(reactions);
            arg = Some(payload["reactions"].to_string());
            ("message_reacted", "reactions=$2")
        }
        "hide" => {
            arg = Some(user.to_owned());
            (
                "",
                r#""deletedBy"=array_append(array_remove("deletedBy",$2),$2)"#,
            )
        }
        "recall" => ("message_recalled", r#""isRecalled"=true"#),
        "edit" => {
            let content = account::get(&body, "newContent");
            if content.is_empty() || row["isRecalled"] == true {
                return Err(StatusCode::BAD_REQUEST);
            }
            payload["newContent"] = json!(content);
            arg = Some(content);
            ("message_edited", r#"content=$2,"isEdited"=true"#)
        }
        "pin" => {
            let pin = row["isPinned"] != true;
            if pin {
                let count = sqlx::query_scalar::<_, i64>(
                    r#"SELECT count(*) FROM "Messages" WHERE "conversationId"=$1 AND "isPinned""#,
                )
                .bind(&room)
                .persistent(false)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if count >= 3 {
                    return Err(StatusCode::BAD_REQUEST);
                }
            }
            payload["pinned"] = json!(pin);
            if pin {
                ("message_pinned", r#""isPinned"=true,"pinnedAt"=now()"#)
            } else {
                ("message_unpinned", r#""isPinned"=false,"pinnedAt"=null"#)
            }
        }
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    // Only constant clauses selected above are interpolated. User data is bound.
    let sql = format!(
        r#"UPDATE "Messages" AS m SET {clause},"updatedAt"=now() WHERE id=$1 RETURNING to_jsonb(m) || jsonb_build_object('createdAt',"createdAt" AT TIME ZONE 'UTC','updatedAt',"updatedAt" AT TIME ZONE 'UTC','pinnedAt',"pinnedAt" AT TIME ZONE 'UTC')"#
    );
    let mut query = sqlx::query_scalar::<_, Value>(&sql)
        .bind(id)
        .persistent(false);
    if let Some(v) = arg {
        query = query.bind(v)
    }
    let updated = query.fetch_one(&mut *tx).await.map_err(db)?;
    if op == "pin" {
        for k in ["content", "type", "pinnedAt"] {
            payload[k] = updated[k].clone();
        }
        payload["senderName"] = json!(sqlx::query_scalar::<_, Option<String>>(
            r#"SELECT "fullName" FROM "Users" WHERE id=$1"#
        )
        .bind(updated["senderId"].as_str())
        .persistent(false)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .flatten());
    }
    tx.commit().await.map_err(db)?;
    if op == "hide" {
        return Ok(ok(json!({"success":true})));
    }
    let mut public = updated;
    public.as_object_mut().unwrap().remove("deletedBy");
    if op == "recall" {
        public["content"] = json!("");
    }
    payload["data"] = public;
    let _ = io.to(ids).emit(event, &payload).await;
    Ok(ok(payload))
}
