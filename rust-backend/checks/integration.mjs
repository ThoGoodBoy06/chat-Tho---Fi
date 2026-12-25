import {exercise} from './realtime.mjs'
import EmbeddedPostgres from "embedded-postgres"
import {spawn} from 'node:child_process'
import fs from "node:fs"
import path from 'node:path'
import {Client} from 'pg'
import assert from 'node:assert/strict'
import {setTimeout as wait} from "node:timers/promises"
const password=crypto.randomUUID(),port=56138
const databaseDir=fs.mkdtempSync(path.resolve("test-"))
const pg=new EmbeddedPostgres({databaseDir,port,user:'postgres',password,persistent:false,authMethod:'scram-sha-256',initdbFlags:['--encoding=UTF8','--locale=C','--no-sync'],postgresFlags:['-h','127.0.0.1']})
let child,c
try{
 await pg.initialise();await pg.start()
 const url='postgres://postgres:'+password+'@127.0.0.1:'+port+'/postgres'
 c=new Client({connectionString:url})
 await c.connect()
 const schema=fs.readFileSync(new URL('../../prisma/schema.prisma',import.meta.url),'utf8')
 for(const [,table,body] of schema.matchAll(/model (\w+) \{([\s\S]*?)\n\}/g)){
 let cols=[]
 for(const l of body.split('\n')){
 const p=l.match(/^\s*(\w+)\s+(String|Int|DateTime|Boolean|Json)(\[\])?/)
 if(!p)continue
 const [,name,t,arr]=p
 let def=l.match(/@default\((true|false|\d+|"[^"]*")\)/)?.[1]?.replaceAll('"',"'")??(arr?"'{}'":l.includes('@default(now())')?'now()':null)
 cols.push('"'+name+'" '+({String:'text',Int:'integer',DateTime:'timestamp',Boolean:'boolean',Json:'jsonb'})[t]+(arr||'')+(def?' DEFAULT '+def:'')+(name=='id'?' PRIMARY KEY':''))
 }
 await c.query('create table "'+table+'" ('+cols.join(',')+')')
 }
 await c.query('CREATE UNIQUE INDEX cfgkey ON "SystemConfig" (key)')
 child=spawn(process.env.FLASH_TEST_BIN || path.resolve('../target/debug/flashchat-api'+(process.platform==='win32'?'.exe':'')),[],{env:{...process.env,DATABASE_URL:url,JWT_SECRET:crypto.randomUUID(),PORT:'39721',FIREBASE_SERVICE_ACCOUNT:'',GEMINI_API_KEY:'',OPENAI_API_KEY:'',R2_ACCOUNT_ID:'example',R2_BUCKET_NAME:'test',R2_ACCESS_KEY_ID:'fixture',R2_SECRET_ACCESS_KEY:crypto.randomUUID(),R2_PUBLIC_DOMAIN:'https://media.example.org',BIND_HOST:'127.0.0.1'},windowsHide:true,stdio:'inherit'})
 const base='http://127.0.0.1:39721/api/'
 for(let n=0;n<90;n++){try{if((await fetch(base+'health')).ok)break}catch{}await wait(500)}
 async function api(route,token,body,code=200,method=body?'POST':'GET'){
 const r=await fetch(base+route,{method,headers:{'content-type':'application/json',authorization:'Bearer '+token},body:body?JSON.stringify(body):undefined})
 if(r.status!==code)throw Error(route+' expected '+code+' got '+r.status)
 console.log('PASS',route,r.status)
 if(route.startsWith('chat/media-proxy?'))return r.text()
 return r.json()
 }
 let p={username:'an',fullName:'An',password:'demo-pass'}
 const a=await api('auth/register',null,p,201)
 const b=await api('auth/register',null,{...p,username:'binh'},201)
 const l=await api('auth/login',null,{identifier:'AN',password:p.password})
 await api('auth/me',l.token)
 await api('auth/me','invalid',null,401)
 await c.query(`INSERT INTO "Conversations"(id) VALUES('room')`)
 await c.query(`INSERT INTO "ConversationMembers"(id,"conversationId","userId") VALUES('m','room',$1)`,[a.data.id])
 await c.query(`INSERT INTO "Messages"(id,"conversationId","senderId",content,"isPinned") VALUES('x','room',$1,'hello',true),('y','room',$1,'second',false)`,[a.data.id])
 const ids=[a.data.id,b.data.id]
 await c.query('UPDATE "Users" SET "fullName"=$1 WHERE id=$2',['Bình Đặng',ids[1]])
 await c.query('INSERT INTO "FriendRequests"(id,"requesterId","receiverId") VALUES($3,$1,$2)',[...ids,'invite'])
 assert.equal((await api('users/friend-requests',b.token)).data[0].requester.id,ids[0])
 assert.equal((await api('users/search?q=dang',a.token)).data[0].relationship,'pending_sent')
 assert.equal((await api('users/friends',a.token)).data.length,0)
 await c.query('UPDATE "FriendRequests" SET status=$1',['ACCEPTED'])
 assert.equal((await api('users/friends',a.token)).data[0].id,ids[1])
 assert.equal((await api('users/'+ids[1],a.token)).name,'Bình Đặng')
 assert.equal((await api('users/'+ids[1]+'/profile',a.token)).profileAvatarUrl,'/api/users/'+ids[1]+'/avatar')
 await api('users/friends','bad',null,401)
 await c.query('INSERT INTO "Notifications"(id,"userId","senderId") VALUES($3,$1,$2),($4,$1,$2)',[...ids,'n1','n2'])
 assert.equal((await api('users/notifications',a.token)).data[0].Sender.id,ids[1])
 await api('users/notifications/n1/read',b.token,null,404,'PATCH')
 await api('users/notifications/n1/read',a.token,null,200,'PATCH')
 await api('users/notifications/read-all',a.token,null,200,'PATCH')
 assert.ok((await api('users/notifications',a.token)).data.every(n=>n.isRead))
 assert.equal((await api('chat/group/room/members',a.token)).members[0].userId,ids[0])
 await api('chat/group/room/members',b.token,null,403)
 await api('users/change-password',b.token,{oldPassword:'invalid',newPassword:'test-pass2'},400)
 await api('users/change-password',b.token,{currentPassword:p.password,newPassword:'test-pass2'},200,'PUT')
 await api('auth/login',null,{identifier:'binh',password:'test-pass2'})
 const q=await api('chat/conversations',a.token)
 assert.equal(q.data.length,1)
 const history=await api('chat/room/messages?limit=1',a.token)
 assert.equal(history.hasMore,true)
 const next=await api('chat/room/messages?limit=1&before=y',a.token)
 assert.equal(next.data[0].content,'hello')
 await api('chat/room/messages',b.token,null,404)
 await api('chat/room/pins',a.token)
 await api('chat/room/search?q=hello',a.token)
 await api('chat/room/pins',b.token,null,403)
 await c.query('UPDATE "Users" SET "tokenVersion"=1')
 await api('auth/me',a.token,null,401)
 await exercise(api,c)
}finally{child?.kill();await c?.end();await pg.stop().catch(async e=>{if(e.code!=="EBUSY"||e.path!==databaseDir)throw e;for(let n=0;;n++){try{fs.rmdirSync(databaseDir);break}catch(err){if(err.code!=="EBUSY"||n>40)throw err;await wait(100)}}});}
