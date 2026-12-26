// Compare the original Express declarations with the native Axum routes.
// This checks the method and path only. The integration suite checks behavior.
const fs = require('node:fs')
const path = require('node:path')
const root = path.resolve(__dirname, '../..')
const read = p => fs.readFileSync(path.join(root,p),'utf8')
const old = new Set()
const current = new Set()
function add(set,method,url) {
 set.add(method.toUpperCase()+' '+url.replace(/\/:\w+|\/\{\w+\}/g,'/:id').replace(/\/$/,''))
}
function original(file,base){
 for(const [,method,url] of read(file).matchAll(/(?:router|app)\.(get|post|put|patch|delete)\(\s*['"]([^'"]+)['"]/g)){
  if(base||url.startsWith('/api/'))add(old,method,base+url)
 }
}
for (const [file,prefix] of Object.entries({user:'users',admin:'admin',auth:'auth',chat:'chat',ai:'ai',news:'news'}))original('routes/'+file+'.routes.js','/api/'+prefix)
original('server.js','')
original('services/push_probe.service.js','')
for(const file of fs.readdirSync(path.join(root,'rust-backend/src')).filter(f=>f.endsWith('.rs'))){
 // Collapse anonymous async handlers before matching chained methods.
 const source=read('rust-backend/src/'+file)
   .replace(/\((?:move\s+)?\|\|\s*async\s+(?:move\s+)?\{[ \t]*\r?\n[\s\S]*?^\s*\}\)/gm,'(closure)').replace(/\(\|\|\s*async\s*\{[^\n]*\}\)/g,'(closure)')
 for(const [,url,handlers] of source.matchAll(/\.route\(\s*"([^"]+)"\s*,\s*((?:(?:axum::routing::)?(?:post|get|put|delete|patch)\([^()]*(?:\([^()]*\)[^()]*)*\)\.?)+)/g)){
  const prefix=file.startsWith('admin')||url.startsWith('/notifications/')?'/api/admin':''
  for(const [,method] of handlers.matchAll(/\b(post|get|put|delete|patch)\(/g)){
   if(url==='/api/auth/{action}')for(const action of ['login','register','reset-password'])add(current,method,'/api/auth/'+action)
   else if(url==='/api/chat/group/{operation}')for(const action of ['create','add','kick','dissolve','role','rename','avatar'])add(current,method,'/api/chat/group/'+action)
   else add(current,method,prefix+url)
  }
 }
}
const missing=[...old].filter(k=>!current.has(k))
console.log('Original HTTP method/path pairs:',old.size,'unmatched:',missing)
const events=[...read('sockets/socketHandler.js').matchAll(/socket\.on\(["']([^"']+)["']/g)].map(m=>m[1])
const handlers=['realtime','rooms','friends','calls'].map(f=>read('rust-backend/src/'+f+'.rs')).join('\n')
const absent=events.filter(e=>!handlers.includes('"'+e+'"'))
console.log('Original socket event names:',events.length,'unmatched:',absent)
if(missing.length||absent.length)process.exitCode=1
