WITH members AS (
 SELECT "userId",nickname,"deletedAt" FROM "ConversationMembers" WHERE "conversationId"=$1
), access AS (SELECT "deletedAt" AS cutoff FROM members WHERE "userId"=$2 LIMIT 1),
anchor AS (SELECT "createdAt",id FROM "Messages" WHERE "conversationId"=$1 AND id=$3),
page AS (
 SELECT m.id,m."conversationId",m."senderId",m.type,m."replyMessageId",m."isDeleted",m."isRecalled",
 m."isRead",m."isDelivered",m."isEdited",m."isPinned",m."isForwarded",m."pinnedAt",m.reactions,m."createdAt",m."updatedAt",
 CASE WHEN left(m.content,5)='data:' THEN '/api/chat/messages/'||m.id||'/media' ELSE m.content END AS content,
 CASE WHEN left(m."imageUrl",5)='data:' OR left(m.content,10)='data:image' THEN '/api/chat/messages/'||m.id||'/media' ELSE m."imageUrl" END AS "imageUrl",
 CASE WHEN left(m."videoUrl",5)='data:' OR left(m.content,10)='data:video' THEN '/api/chat/messages/'||m.id||'/media' ELSE m."videoUrl" END AS "videoUrl",
 CASE WHEN left(m."audioUrl",5)='data:' OR left(m.content,10)='data:audio' THEN '/api/chat/messages/'||m.id||'/media' ELSE m."audioUrl" END AS "audioUrl",
 CASE WHEN left(m."fileUrl",5)='data:' OR left(m.content,10)='data:file' THEN '/api/chat/messages/'||m.id||'/media' ELSE m."fileUrl" END AS "fileUrl",
 json_build_object('id',m."senderId",'fullName',coalesce(u."fullName",'Người dùng'),'avatar','/api/users/'||m."senderId"||'/avatar') AS "Users",
 CASE WHEN p.id IS NOT NULL THEN json_build_object('id',p.id,'senderId',p."senderId",'type',p.type,'senderName',pu."fullName",'isRecalled',p."isRecalled",
 'content',CASE WHEN p."isRecalled" THEN '' WHEN left(p.content,5)='data:' THEN '[Tệp đính kèm]' ELSE left(p.content,300) END) END AS "replyMessage"
 FROM "Messages" m JOIN access ON true
 LEFT JOIN "Users" u ON u.id=m."senderId"
 LEFT JOIN "Messages" p ON p.id=m."replyMessageId" AND p."conversationId"=$1 AND NOT coalesce($2=ANY(p."deletedBy"),false) AND (cutoff IS NULL OR p."createdAt">cutoff)
 LEFT JOIN "Users" pu ON pu.id=p."senderId"
 WHERE m."conversationId"=$1 AND NOT coalesce($2=ANY(m."deletedBy"),false) AND (cutoff IS NULL OR m."createdAt">cutoff)
 AND ($3::text IS NULL OR (m."createdAt",m.id)<(SELECT "createdAt",id FROM anchor))
 ORDER BY m."createdAt" DESC,m.id DESC LIMIT ($4::bigint+1)
)
SELECT json_build_object('success',true,'theme',coalesce(c.theme,'default'),
'nicknames',coalesce((SELECT json_object_agg("userId",nickname) FROM members WHERE nickname IS NOT NULL AND "userId" IS NOT NULL),'{}'),
'blockState',coalesce((SELECT json_build_object('blocked',true,'blockerId',"blockerId",'blockedId',"blockedId") FROM "Block"
WHERE c.type='private' AND (("blockerId"=$2 AND "blockedId" IN(SELECT "userId" FROM members)) OR ("blockedId"=$2 AND "blockerId" IN(SELECT "userId" FROM members))) LIMIT 1),'{"blocked":false,"blockerId":null,"blockedId":null}'),
'hasMore',(SELECT count(*)>$4 FROM page),
'data',coalesce((SELECT json_agg(p ORDER BY p."createdAt",p.id) FROM (SELECT * FROM page ORDER BY "createdAt" DESC,id DESC LIMIT $4) p),'[]'))
FROM "Conversations" c WHERE c.id=$1 AND EXISTS(SELECT 1 FROM access) AND ($3 IS NULL OR EXISTS(SELECT 1 FROM anchor))
