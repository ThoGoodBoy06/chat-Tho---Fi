const vm=require('node:vm'), fs=require('node:fs'), assert=require('node:assert/strict')
const events={},origin='https://example.org'
const cache={match:async()=>new Response('saved'),put:async()=>{}}
let finish, background
vm.runInNewContext(fs.readFileSync(__dirname+'/../../flutter_frontend/web/app_service_worker.js','utf8'),{
  URL,Response,setTimeout,self:{location:{href:origin,origin},addEventListener:(name,fn)=>events[name]=fn},
  caches:{open:async()=>cache},fetch:()=>new Promise(resolve=>finish=resolve)
})
function read(path,mode='cors'){
  let result
  events.fetch({request:{method:'GET',mode,headers:new Headers(),url:origin+path},
    respondWith:p=>result=p,waitUntil:p=>background=p})
  return result
}
async function test(){
  assert.equal(read('/api/chat/conversations'),undefined)
  assert.equal(read('/main.dart.js?v=next'),undefined)
  const start=Date.now()
  const page=read('/','navigate')
  setTimeout(()=>finish(new Response('fresh')),1600)
  assert.equal(await (await page).text(),'saved')
  console.log('Cached navigation',Date.now()-start,'ms')
  await background
  const fast=read('/','navigate')
  finish(new Response('fresh'))
  assert.equal(await (await fast).text(),'fresh')
  await background
}
test().catch(e=>{console.error(e);process.exitCode=1})
