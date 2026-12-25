import EmbeddedPostgres from "embedded-postgres"
import {spawn} from 'node:child_process'
import fs from "node:fs"
import path from 'node:path'
import {Client} from 'pg'
import assert from 'node:assert/strict'
import {setTimeout as wait} from "node:timers/promises"
const password=crypto.randomUUID(),port=56138
const pg=new EmbeddedPostgres({databaseDir:path.resolve('test-'+crypto.randomUUID()),port,user:'postgres',password,persistent:false,authMethod:'scram-sha-256',initdbFlags:['--encoding=UTF8','--locale=C','--no-sync'],postgresFlags:['-h','127.0.0.1']})
import http from 'node:http'
import {WebSocketServer,WebSocket} from 'ws'
import {once} from 'node:events'
const mock=http.createServer((req,res)=>res.end(JSON.stringify({path:req.url,method:req.method})))
const sockets=new WebSocketServer({server:mock})
sockets.on('connection',ws=>ws.on('message',m=>ws.send(m)))
mock.listen(0,'127.0.0.1')
await once(mock,'listening')
const fixture=fs.mkdtempSync(path.resolve('compat-'))
// Stand in for the authenticated Node handler, using only disposable test data.
fs.writeFileSync(path.join(fixture,'server.js'),`
const parent=process.ppid;setInterval(()=>{try{process.kill(parent,0)}catch{process.exit(0)}},500)
const http=require('http')
http.createServer(async(req,res)=>{
 let body=''
 for await(const chunk of req) body+=chunk
 const r=await fetch(process.env.FLASH_WRITER,{method:'POST',headers:{'content-type':'application/json','x-writer':process.env.FLASH_KEY},body})
 res.statusCode=r.status
 res.end(await r.text())
}).listen(Number(process.env.PORT),'127.0.0.1')
`)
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
 child=spawn(process.env.FLASH_TEST_BIN || path.resolve('../target/debug/flashchat-api'+(process.platform==='win32'?'.exe':'')),[],{env:{...process.env,DATABASE_URL:url,JWT_SECRET:crypto.randomUUID(),PORT:'39721',FLASH_COMPAT:'0',LEGACY_PORT:String(mock.address().port),BIND_HOST:'127.0.0.1'},windowsHide:true,stdio:'inherit'})
 const base='http://127.0.0.1:39721/api/'
 for(let n=0;n<90;n++){try{if((await fetch(base+'health')).ok)break}catch{}await wait(500)}
 async function api(route,token,body,code=200){
 const r=await fetch(base+route,{method:body?'POST':'GET',headers:{'content-type':'application/json',authorization:'Bearer '+token},body:body?JSON.stringify(body):undefined})
 if(r.status!==code)throw Error(route+' expected '+code+' got '+r.status)
 console.log('PASS',route,r.status)
 return r.json()
 }
 const forwarded=await api('chat/room/messages','fake',{content:'test'})
 assert.deepEqual(forwarded,{path:'/api/chat/room/messages',method:'POST'})
 const ws=new WebSocket('ws://127.0.0.1:39721/socket.io/?transport=websocket',{handshakeTimeout:4000})
 await once(ws,'open')
 ws.send('echo')
 assert.equal(String((await once(ws,'message',{signal:AbortSignal.timeout(5000)}))[0]),'echo')
 ws.close()
 console.log('PASS WebSocket')
 let p={username:'an',fullName:'An',password:'demo-pass'}
 const a=await api('auth/register',null,p,201)
 const b=await api('auth/register',null,{...p,username:'binh'},201)
 const l=await api('auth/login',null,{identifier:'AN',password:p.password})
 await api('auth/me',l.token)
 await api('auth/me','invalid',null,401)
 await c.query(`INSERT INTO "Conversations"(id) VALUES('room')`)
 await c.query(`INSERT INTO "ConversationMembers"(id,"conversationId","userId") VALUES('m','room',$1)`,[a.data.id])
 await c.query(`INSERT INTO "Messages"(id,"conversationId","senderId",content,"isPinned") VALUES('x','room',$1,'hello',true),('y','room',$1,'second',false)`,[a.data.id])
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
 child.kill()
 await once(child,'exit')
 child=spawn(process.env.FLASH_TEST_BIN || path.resolve('../target/debug/flashchat-api'+(process.platform==='win32'?'.exe':'')),[],{cwd:fixture,env:{...process.env,DATABASE_URL:url,JWT_SECRET:crypto.randomUUID(),PORT:'39721',FLASH_COMPAT:'1',LEGACY_PORT:'39722',BIND_HOST:'127.0.0.1'},windowsHide:true,stdio:'inherit'})
 for(let n=0;n<100;n++){try{if((await fetch(base+'health')).ok)break}catch{}await wait(500)}
 const message={conversationId:'room',senderId:a.data.id,kind:'text',content:'Test',image:false,video:false,replyMessageId:'x'}
 await wait(1000)
 const saved=await api('chat/room/messages',a.token,message)
 assert.equal(saved.Users.id,a.data.id)
 assert.equal(saved.replyMessageId,'x')
 await api('chat/room/messages',b.token,{...message,senderId:b.data.id},403)
 await api('chat/room/messages',a.token,{...message,replyMessageId:'missing'},403)
 assert.equal((await c.query('SELECT count(*) FROM "Messages"')).rows[0].count,'3')

}finally{for(const client of sockets.clients)client.terminate();mock.close();child?.kill();await c?.end();await pg.stop();fs.unlinkSync(path.join(fixture,"server.js"));fs.rmdirSync(fixture)}
