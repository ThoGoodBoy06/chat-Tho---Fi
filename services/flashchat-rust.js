// Local authenticated handoff. Only existing Express authentication sets req.user.
const { spawn } = require('node:child_process');
const { randomBytes } = require('node:crypto');
const { createInterface } = require('node:readline');
let child;
let endpoint;
let nextAttempt = 0;
function launch() {
  if (child || !process.env.FLASH_RUST_BIN || Date.now() < nextAttempt) return;
  nextAttempt = Date.now()+30000;
  const secret = randomBytes(32).toString('hex');
  child = spawn(process.env.FLASH_RUST_BIN, [], {
    windowsHide:true, stdio:['ignore','pipe','inherit'],
    env:{ PATH:process.env.PATH, DATABASE_URL:process.env.DATABASE_URL, FLASH_INTERNAL_TOKEN:secret }
  });
  const current = child;
  createInterface({input:current.stdout}).once('line', line => {
    const port = Number(line);
    if (current === child && Number.isInteger(port) && port>0 && port<65536)
      endpoint = {url:'http://127.0.0.1:'+port,secret};
  });
  current.once('error',()=>console.warn('Rust unavailable. Using Prisma.'));
  current.once('close',()=>{if(child===current){child=null;endpoint=null;}});
}
launch();
process.once('exit',()=>child?.kill());

module.exports = action => async function read(req,res,next) {
  if (!endpoint) { launch();return next(); }
  const {url,secret}=endpoint;
  const q=typeof req.query.q==='string'?req.query.q:'';
  try {
    const result=await fetch(url+'/chat/'+encodeURIComponent(req.params.conversationId)+'/'+action+'?q='+encodeURIComponent(q),{
      headers:{'x-flash-user':req.user.id,'x-flash-service':secret},
      signal:AbortSignal.timeout(9500),redirect:'error'
    });
    if(result.status>=500)return next();
    const data=await result.json();
    return res.status(result.status).json(data);
  } catch { return next(); }
};
