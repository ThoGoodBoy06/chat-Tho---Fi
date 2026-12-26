WITH edges AS (
 SELECT CASE WHEN "requesterId"=$1 THEN "receiverId" ELSE "requesterId" END AS peer,
 CASE WHEN status='ACCEPTED' THEN 3 WHEN status='PENDING' THEN CASE WHEN "requesterId"=$1 THEN 2 ELSE 1 END END AS priority
 FROM "FriendRequests" WHERE $1 IN ("requesterId","receiverId")
 UNION ALL
 SELECT CASE WHEN "senderId"=$1 THEN "receiverId" ELSE "senderId" END,
 CASE upper(status) WHEN 'ACCEPTED' THEN 3 WHEN 'PENDING' THEN 2 END
 FROM "Friends" WHERE $1 IN ("senderId","receiverId")
), peers AS (SELECT peer,max(priority) AS priority FROM edges GROUP BY peer),
people AS (
 SELECT id,coalesce(nullif("fullName",''),username) AS "fullName", username,phone,email,"isOnline",
 "lastActive" AT TIME ZONE 'UTC' AS "lastActive",
 CASE WHEN trim(coalesce(avatar,''))<>'' THEN '/api/users/'||id||'/avatar?v='||coalesce(floor(extract(epoch from "updatedAt")*1000)::bigint,0) END AS avatar,
 CASE WHEN id=$1 THEN 'SELF' WHEN priority=3 THEN 'FRIEND' WHEN priority IN (1,2) THEN 'PENDING' ELSE 'NONE' END AS status,
 CASE WHEN id=$1 THEN 'self' WHEN priority=3 THEN 'friends' WHEN priority=2 THEN 'pending_sent' WHEN priority=1 THEN 'pending_received' ELSE 'none' END AS relationship
 FROM "Users" LEFT JOIN peers ON peer=id
 WHERE (NOT $2 OR (priority=3 AND id<>$1))
 LIMIT CASE WHEN $2 THEN NULL ELSE 200 END
)
SELECT (to_jsonb(p)||jsonb_build_object('hasAvatar',avatar IS NOT NULL)) ||
 CASE WHEN $2 THEN jsonb_build_object('avatarUrl',avatar,'avatar_url',avatar) ELSE '{}'::jsonb END FROM people p
