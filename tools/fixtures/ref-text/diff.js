const M='/private/tmp/claude-501/s/745233130673/scratchpad/ref/text/proj/node_modules/';
const {spawnSync}=require('child_process');const p5=require(M+'parse5');const xp=require(M+'xml-parser-xo');
const B=process.argv[2];let seed=+process.argv[3]||1;
const rnd=()=>{seed=(seed+0x6D2B79F5)|0;let t=Math.imul(seed^(seed>>>15),1|seed);t=(t+Math.imul(t^(t>>>7),61|t))^t;return((t^(t>>>14))>>>0)/4294967296};
const pick=a=>a[Math.floor(rnd()*a.length)];const rep=(n,f)=>Array.from({length:Math.floor(rnd()*n)},f);
const ws=()=>pick(['','','',' ','\n','\t ','\r\n']);
const val=d=>{const r=rnd();if(d>4||r<.4)return pick(['1','-0','0','1.5','1e5','12.5E-3','true','false','null','"a"','"é😀"','"\\u00e9\\n"','""','"a b"']);
 if(r<.7)return '['+ws()+rep(5,()=>ws()+val(d+1)+ws()).join(',')+']';return '{'+ws()+rep(5,()=>ws()+pick(['"a"','"b"','"é"','""','"1"'])+ws()+':'+ws()+val(d+1)+ws()).join(',')+'}'};
const mutate=s=>{const n=1+Math.floor(rnd()*2);let c=[...s];for(let i=0;i<n;i++){const at=Math.floor(rnd()*(c.length+1));const r=rnd();if(r<.35)c.splice(at,1);else if(r<.8)c.splice(at,0,pick([...'{}[],:"\\ 01-+.eEtfn\n\u0001x']));else c.length=at}return c.join('')};
const run=xs=>spawnSync(B,['lines'],{input:xs.map(x=>JSON.stringify(x)).join('\n')+'\n',maxBuffer:1<<30}).stdout.toString().trim().split('\n').map(JSON.parse);
const N=40000;let bad=0;const report=(...a)=>{if(bad++<4||a[0]!=='html tree')console.log(...a.map(x=>typeof x==='string'?JSON.stringify(x):x))};
// JSON
{const xs=[];for(let i=0;i<N;i++){const v=ws()+val(0)+ws();xs.push({l:'json',s:rnd()<.5?v:mutate(v)})}
const viable=s=>{try{JSON.parse(s);return true}catch(e){const m=/position (\d+)/.exec(e.message);return m?+m[1]>=s.length:/^Unexpected end/.test(e.message)}};
let ok=0,err=0;run(xs).forEach((r,i)=>{const s=xs[i].s;if(s.includes('{{')||/\/[\/*]/.test(s))return;let v,e;try{v=JSON.parse(s)}catch(x){e=x}
 if(e){err++;const m=/position (\d+)/.exec(e.message);let at;if(m)at=+m[1];else{at=s.length;if(!/^Unexpected end/.test(e.message))for(let n=1;n<=s.length;n++)if(!viable(s.slice(0,n))){at=n-1;break}}
  const b=Buffer.byteLength(s.slice(0,at));if(r.e!==b)report('json error',s,b,r,e.message)}
 else{ok++;if(r.o===undefined||JSON.stringify(JSON.parse(r.o))!==JSON.stringify(v))report('json value',s,r);
  // layout: same as V8 when numbers and strings are already in V8's form
  const a=JSON.stringify(v,null,4);if(r.o.replace(/[^\n ]/g,'')!==a.replace(/[^\n ]/g,'')&&JSON.stringify(v)===s.replace(/[ \t\r\n]/g,''))report('json layout',s,r.o,a)}});console.log('json',ok,'valid',err,'invalid');}
// XML
{const x=d=>{const r=rnd();if(d>4||r<.3)return pick(['<e/>','<e a="1"  b = "2 > 1"/>','text',' ','\n  ','<!-- c -->','<![CDATA[ <z> ]]>','&amp;','a\n b','<?p q?>']);const n=pick(['a','b','n:c']);return `<${n}${pick([''," k='v'",'\n k="v w"'])}>`+rep(5,()=>x(d+1)).join('')+`</${n}>`};
const xs=[];for(let i=0;i<N;i++)xs.push({l:'xml',s:'<r>'+rep(5,()=>x(0)).join('')+'</r>'});
// own reading of the content: trees of tokens with white-space-only text dropped where an element has no other text
const tree=s=>{const re=/<!--[^]*?-->|<!\[CDATA\[[^]*?\]\]>|<\?[^]*?\?>|<\/?[^>"']*(?:(?:"[^"]*"|'[^']*')[^>"']*)*>|[^<]+/g;const root={k:[],t:'root'};const st=[root];for(const m of s.match(re)){const top=st[st.length-1];if(m.startsWith('</')){const n=st.pop();const text=n.k.some(c=>typeof c==='string'&&(c.startsWith('<![')||(!c.startsWith('<')&&/[^ \t\r\n]/.test(c))));const child=n.k.some(c=>typeof c!=='string'||(c.startsWith('<')&&!c.startsWith('<![')));if(!text&&child)n.k=n.k.filter(c=>typeof c!=='string'||c.startsWith('<'))}
 else if(/^<[^!?]/.test(m)){const norm=m.replace(/("[^"]*"|'[^']*')|\s+/g,(a,q)=>q||' ').replace(/ ?= ?/g,'=').replace(/ (\/?>)$/,'$1');if(m.endsWith('/>'))top.k.push({t:norm,k:[]});else{const n={t:norm,k:[]};top.k.push(n);st.push(n)}}else top.k.push(m)}
 root.k=root.k.filter(c=>typeof c!=='string'||c.trim());return JSON.stringify(root)};
let n=0;run(xs).forEach((r,i)=>{n++;if(r.o===undefined||tree(r.o)!==tree(xs[i].s))report('xml',xs[i].s,r)});console.log('xml',n);}
// HTML
{const parts=['<div>','</div>','<p>','</p>','<b>','</b>','<span>','</span>','<a href="x  y"  id=z>','</a>','<ul>','</ul>','<li>','</li>','<table>','</table>','<tr>','<td>','</td>','</tr>','<select><option>1<option>2</select>','<br>','<hr>','<img src=a>','<pre> x\n  y ','</pre>','<script> a  <  b </script>','<style> a  {} </style>','<textarea> q\n  r </textarea>','<!-- c  c -->','word','two  words','\n',' ','\n\n  ','&lt;','<h1>','</h1>','<x-y>','</x-y>','<input  disabled value = "a  b">','<svg><path d="M0  0"/></svg>','<button>','</button>','<!-- <p> -->','<meta name=a>'];
const xs=[];for(let i=0;i<N;i++)xs.push({l:'html',s:pick(['','<!doctype html>','<!doctype html><html><head><title> T  t </title></head><body>'])+rep(14,()=>pick(parts)).join('')});
const BLOCK=new Set('html head body div p ul li table tbody tr td h1 hr pre option select'.split(' '));
const RAW=new Set(['pre','script','style','textarea','title']);
const flat=s=>{const out=[];const w=(n,raw)=>{for(const c of n.childNodes||[]){if(c.nodeName==='#text'){out.push(raw?{r:c.value}:{t:c.value})}else if(c.nodeName==='#comment')out.push({m:'<!--'+c.data});else if(c.nodeName==='#documentType')out.push({b:'doctype'});else{const at=(c.attrs||[]).map(a=>a.name+'='+a.value).join('|');out.push({[BLOCK.has(c.nodeName)?'b':['script','style','meta'].includes(c.nodeName)?'h':'i']:'<'+c.nodeName+' '+at});w(c,raw||RAW.has(c.nodeName));out.push({[BLOCK.has(c.nodeName)?'b':['script','style','meta'].includes(c.nodeName)?'h':'i']:'</'+c.nodeName})}}};w(p5.parse(s));
 // visible text: collapse white space, drop it next to blocks, look through hidden elements
 let r='',space=false,edge=true;const hid=[];for(const o of out){if(o.r!==undefined){r+='[raw:'+o.r+']';continue}if(o.t!==undefined){for(const ch of o.t){if(/[ \t\n\r\f]/.test(ch)){space=true}else{if(space&&!edge)r+=' ';space=false;edge=false;r+=ch}}continue}
  if(o.b){r+=o.b+'>';space=false;edge=true;continue} if(o.h||o.m){r+=''+(o.h||o.m)+'>';continue}
  if(o.i){r+=o.i+'>';if(/^<(img|input|svg|textarea|button)/.test(o.i)||/^<\/(svg|textarea|button)/.test(o.i)){edge=false}}}
 return r.replace(/ /g,' ')};
const order=s=>flat(s);
let n=0;run(xs).forEach((r,i)=>{n++;if(r.o===undefined)return report('html none',xs[i].s,r);const a=order(xs[i].s),b=order(r.o);const strip=t=>t.replace(/\[raw:[^]*?\]/g,m=>m).replace(/(?<!\[raw:[^\]]*) /g,'');if(strip(a)!==strip(b))report('html tree',xs[i].s,r.o,a,b);});console.log('html',n);}
console.log('bad',bad);
