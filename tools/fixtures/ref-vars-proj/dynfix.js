// node dynfix.js <out.json> <seeds> <shapeSamples>
const [,,out,SEEDS,SHAPES]=process.argv;
process.env.TZ='Asia/Jakarta';
const NOW=1735052745678, RealDate=Date;
global.Date=class extends RealDate{constructor(...a){a.length?super(...a):super(NOW)}static now(){return NOW}};
let next=null;
const mulberry=(a)=>()=>{a|=0;a=a+0x6D2B79F5|0;let t=Math.imul(a^a>>>15,1|a);t=t+Math.imul(t^t>>>7,61|t)^t;return (t^t>>>14)>>>0};
const rng=require('./node_modules/uuid/dist/rng.js');
rng.default=()=>{const b=Buffer.alloc(16);for(let i=0;i<4;i++)b.writeUInt32LE(next(),i*4);return b};
Math.random=()=>next()/4294967296;
const faker=require('@faker-js/faker/locale/en');
faker.mersenne.rand=(max,min)=>Math.floor(next()/4294967296*(max-min)+min);
const {Property}=require('postman-collection');
const names=Object.keys(require('postman-collection/lib/superstring/dynamic-variables.js'));
const run=(n,seed)=>{next=mulberry(seed);return Property.replaceSubstitutions('{{'+n+'}}',[])};
const samples={},shapes={};
for(const n of names){samples[n]=[];for(let s=1;s<=+SEEDS;s++)samples[n].push(run(n,s));
 const seen=new Set();let min=1e9,max=0;const chars=new Set();
 for(let i=0;i<+SHAPES;i++){const v=run(n,1e6+i);seen.size<=40&&seen.add(v);const l=[...v].length;min=Math.min(min,l);max=Math.max(max,l);for(const c of v)chars.add(c)}
 shapes[n]=seen.size<=40?{one_of:[...seen].sort()}:{min,max,chars:[...chars].sort().join('')}}
const dates=[];
for(const [tz,ms] of [['UTC',0],['Asia/Jakarta',1735052745678],['America/St_Johns',1735052745678],['America/St_Johns',1720000000999],['Asia/Kathmandu',951782399000],['Pacific/Kiritimati',1735689599000]]){process.env.TZ=tz;const d=new RealDate(ms);const text=d.toString();dates.push({ms,offset_seconds:-d.getTimezoneOffset()*60,name:text.slice(text.indexOf('(')+1,-1),text,iso:d.toISOString()})}
require('fs').writeFileSync(out,JSON.stringify({source:'postman-collection 5.3.1, @faker-js/faker 5.5.3',now_ms:NOW,names,dates,samples,shapes},null,1)+'\n');
