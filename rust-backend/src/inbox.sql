WITH rooms AS (
 SELECT row_to_json(cm) AS membership, c.id, c.type, c.name, c."createdBy", c.theme,c.nicknames,c."createdAt",
 CASE WHEN left(c.avatar,5)='data:' THEN NULL ELSE c.avatar END AS avatar,
 msg."createdAt" AS activity, msg.id AS last_id, row_to_json(msg) AS latest
 FROM "ConversationMembers" cm JOIN "Conversations" c ON c.id=cm."conversationId"
 LEFT JOIN LATERAL (
   SELECT id,"conversationId","senderId",type,"isRead","isDelivered","isRecalled","isDeleted","createdAt",
     CASE WHEN left(content,5)='data:' THEN CASE left(content,10) WHEN 'data:image' THEN 'Đã gửi một hình ảnh' WHEN 'data:video' THEN 'Đã gửi một video' WHEN 'data:audio' THEN 'Đã gửi một tin nhắn thoại' ELSE '[Tệp đính kèm]' END ELSE left(content,300) END AS content,
     CASE WHEN left("imageUrl",5)='data:' THEN '/api/chat/messages/'||id||'/media' ELSE left("imageUrl",300) END AS "imageUrl",
     CASE WHEN left("audioUrl",5)='data:' THEN '/api/chat/messages/'||id||'/media' ELSE left("audioUrl",300) END AS "audioUrl",
     CASE WHEN left("videoUrl",5)='data:' THEN '/api/chat/messages/'||id||'/media' ELSE left("videoUrl",300) END AS "videoUrl",
     left("fileUrl",300) AS "fileUrl"
   FROM "Messages" WHERE "conversationId"=c.id AND NOT coalesce($1=ANY("deletedBy"),false)
   ORDER BY "createdAt" DESC,id DESC LIMIT 1
 ) msg ON true
 WHERE cm."userId"=$1 AND (cm."deletedAt" IS NULL OR msg."createdAt">cm."deletedAt")
)
SELECT membership::jsonb || jsonb_build_object('Conversations',jsonb_build_object(
'id',id,'type',type,'name',name,'createdBy',"createdBy",'theme',theme,'nicknames',nicknames,'avatar',avatar,'createdAt',"createdAt",
'Messages',CASE WHEN last_id IS NULL THEN '[]'::jsonb ELSE jsonb_build_array(latest) END,
'_count',jsonb_build_object('Messages',(SELECT count(*) FROM "Messages" m WHERE m."conversationId"=rooms.id AND m."isRead"=false AND m."senderId"<>$1 AND NOT coalesce($1=ANY(m."deletedBy"),false))),
'ConversationMembers',(SELECT jsonb_agg(to_jsonb(cm)||jsonb_build_object('Users',jsonb_build_object(
'id',u.id,'fullName',u."fullName",'username',u.username,
'avatar',CASE WHEN trim(coalesce(u.avatar,''))<>'' THEN '/api/users/'||u.id||'/avatar?v='||coalesce(floor(extract(epoch from u."updatedAt")*1000)::bigint,0) END,
'coverPhoto',CASE WHEN trim(coalesce(u."coverPhoto",''))<>'' THEN '/api/users/'||u.id||'/cover?v='||coalesce(floor(extract(epoch from u."updatedAt")*1000)::bigint,0) END,
'bio',u.bio,'isOnline',u."isOnline",'lastActive',u."lastActive")))
FROM "ConversationMembers" cm JOIN "Users" u ON u.id=cm."userId" WHERE cm."conversationId"=rooms.id)))
FROM rooms ORDER BY coalesce(activity,"createdAt") DESC NULLS LAST,id
