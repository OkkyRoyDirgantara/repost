const fs=require('fs'),path=require('path'),{execFileSync}=require('child_process');
const M='/private/tmp/claude-501/s/745233130673/scratchpad/ref/text/proj/node_modules/';
const out=process.argv[2]; fs.mkdirSync(out,{recursive:true});
const save=(n,v)=>fs.writeFileSync(path.join(out,n),JSON.stringify(v,null,1)+'\n');
const mimeFormat=require(M+'mime-format'), iconv=require(M+'iconv-lite'), jsonc=require(M+'jsonc-parser');
const xf=require(M+'xml-formatter'), jb=require(M+'js-beautify'), fileType=require(M+'file-type');

// 1. Content types
const types=['application/json','application/json; charset=utf-8','application/json5','application/vnd.api+json;charset = utf-8','application/problem+json','application/hal+json','application/geo+json','application/x-ndjson','text/json','json','application/manifest+json',
'application/xml','text/xml','application/xml-dtd','application/atom+xml','application/soap+xml; charset=ISO-8859-1','application/wsdl+xml','application/xhtml+xml','application/mbms-protection-description+xml','application/vnd.pwg-xhtml-print+xml','application/xslt+xml',
'text/html','TEXT/HTML',' text / html ;x','text/html; charset="Shift_JIS"',"text/html;charset='gbk'",'text/javascript','application/javascript; charset=latin1','application/x-javascript','application/ecmascript','application/typescript','application/jsonp','text/javascript1.5',
'text/plain','text/plain; encoding=utf-16','text/csv','text/css','text/markdown','text/yaml','application/yaml','text/event-stream','application/x-www-form-urlencoded','application/jwt',
'application/octet-stream','application/pdf','application/zip','application/graphql','message/http','multipart/form-data; boundary=a','audio/mpeg','video/mp4','image/png','image/jpeg','image/bmp','font/woff2','*/*','application/ogg','x','text/html; CHARSET=UTF-8; x=y','text/html;charset=','text/html;mycharset=koi8-r'];
save('content_types.json',types.map(t=>{const r=mimeFormat.lookup(t);return {content_type:t,type:r.type,format:r.format,charset:r.charset||null}}));

// 2. Charsets: every byte or some text, decoded by iconv-lite
const cs=[];
const add=(label,buf)=>{cs.push({charset:label,known:iconv.encodingExists(label),hex:buf.toString('hex'),text:iconv.encodingExists(label)?iconv.decode(buf,label):buf.toString()})};
const all=Buffer.from([...Array(256).keys()]);
for(const l of ['iso-8859-1','latin1','ISO_8859-1','binary'])add(l,all);
for(const l of ['iso-8859-2','iso-8859-5','iso-8859-15','koi8-r'])add(l,all.subarray(0xa0));
for(const l of ['koi8-u'])add(l,all.subarray(0xc0));
for(const l of ['windows-1251','windows-1250'])add(l,all.subarray(0xa0));
add('windows-1252',Buffer.from('4142809394a4e9ff','hex'));
for(const [l,t] of [['utf-8','héllo € 😀'],['utf8','plain'],['shift_jis','日本語テスト'],['cp932','日本語'],['euc-jp','日本語テスト'],['gbk','中文测试'],['gb2312','中文'],['gb18030','中文😀'],['cp936','中文'],['big5','中文測試'],['euc-kr','한국어'],['cp949','한국어'],['utf-16le','héllo 😀'],['utf-16be','héllo 😀'],['utf-16','{"a":"é"}']])add(l,iconv.encode(t,l,{addBOM:false}));
add('utf-16',iconv.encode('{"a":"é"}','utf-16be'));
add('us-ascii',Buffer.from('plain'));
add('nope',Buffer.from('héllo'));
add('utf-8',Buffer.from('6180e9ff62','hex'));
add('utf-8',Buffer.from('61e282','hex'));
add('utf-8',Buffer.concat([Buffer.from([0xef,0xbb,0xbf]),Buffer.from('bom')]));
save('charsets.json',cs);

// 3. JSON: V8 decides what is valid and where the first error is
const isEnd=(s)=>{ // true when `s` is the start of a valid text
  try{JSON.parse(s);return true}catch(e){const m=/position (\d+)/.exec(e.message); if(m)return +m[1]>=s.length; return /^Unexpected end/.test(e.message)}};
const errorAt=(s)=>{try{JSON.parse(s);return null}catch(e){const m=/position (\d+)/.exec(e.message);
  let at; if(m)at=+m[1]; else if(/^Unexpected end/.test(e.message))at=s.length; else{at=s.length;for(let n=1;n<=s.length;n++)if(!isEnd(s.slice(0,n))){at=n-1;break}}
  // cross-check with the prefixes
  let p=s.length;for(let n=1;n<=s.length;n++)if(!isEnd(s.slice(0,n))){p=n-1;break}
  if(p!==at)console.log('differs',JSON.stringify(s),at,p,e.message);
  const b=Buffer.from(s.slice(0,at)); const line=s.slice(0,at).split('\n');
  return {offset:b.length,line:line.length,column:[...line[line.length-1]].length+1}}};
const J=['{}','[]',' { } ','[ ]','[[],{},[{}]]','{"a":1}','{"a":1,"b":[1,2,{"c":null}],"d":{"e":true,"f":false}}','[1]','[[1]]','"x"','1','true','null',' -0 ','[0,-1,1.5,1e5,1E+5,2e-3,-0.0,12345678901234567890123,1.0,1.10]',
'{"a":1,"a":2}','{"b":1,"a":2,"1":3}','["\\u0041\\n\\"\\\\\\/","é😀","\\ud83d"]','["{\\"a\\":[1,2]}","// no","/* no */"]','{\r\n\t"a" : [ 1 ,\n2 ] ,"b":"x"}\n','{"":{"":""}}','["{{a}}","{{"]','[1,2]\n\n','{"long":"'+'x'.repeat(50)+'","é":"ü"}',
'','  ','{','[','[1','[1,','{"a"','{"a":','{"a":1','{"a":1,','"abc','"a\\','"a\\u12','tru','-','1.','1e','1e+','[1,]','{"a":1,}','{,}','{ {','[{"a":1,\n {','[,]','[1 2]','{"a" 1}','{"a":1 "b":2}','{a:1}',"{'a':1}",'[01]','[1.]','[.5]','[+1]','[-]','[-x]','[1.e3]','[1e]','[1e+]','[0x10]','[1_0]','[NaN]','[Infinity]','[undefined]','nul','nulL','trux','truex','[tru]','[TRUE]','1 2','{} {}','{"a":1}{"b":2}','[1]]','[1}','{"a":1]','}',']',':',',','["a\nb"]','["a\tb"]','["\\x"]','["\\u12g4"]','["é","ü" "x"]','{"é":1,\n  "ü" 2}','[1,\n2,\n\n   x]','["abc\u0001"]','[1/2]','1/','{"a":1,"b"}','{"a"::1}','[[1,2],[3,4}','{1:2}','[\u00a01]','[1\u000c]','\u2028[]'];
save('json.json',J.map(s=>{const e=errorAt(s);let o=null;if(!e){const t=s.replace(/\r\n/g,'\n');o=jsonc.applyEdits(t,jsonc.format(t,undefined,{tabSize:4,insertSpaces:true,eol:'\n'})).trim();
  const v=JSON.parse(s);const c=JSON.stringify(v,null,4); if(c!==o){ if(JSON.stringify(v)===s.replace(/\s/g,''))console.log('jsonc and V8 differ',JSON.stringify(s),JSON.stringify(o)) }}
  return {input:s,output:o,error:e}}));

// 4. XML by xml-formatter
const xo={indentation:'    ',collapseContent:true,lineSeparator:'\n',whiteSpaceAtEndOfSelfclosingTag:false};
const X=['<?xml version="1.0"?><a><b>x</b><c/><d  e = "1"\n f="2" /></a>','<a><!-- c --><b> x </b></a>','<a>t<b>x</b> u</a>','<a><![CDATA[ x ]]></a>','<a></a>','<!DOCTYPE a [<!ENTITY x "y">]><a><b/></a>','<a><b>x\n y</b><c><d/></c></a>',
'<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header/><soap:Body><m:Get xmlns:m="urn:x"><m:Name>A &amp; B</m:Name></m:Get></soap:Body></soap:Envelope>',
'<a>\n\n  <b>1</b>\n\t<b>2</b>\r\n</a>\n','<a><?pi x="1"?><b/></a>','<!-- top --><a/>','<a x="1 > 0"><b y="\'"/></a>','<a><b>{{name}}</b><c d="{{x y}}"/></a>','<é><ü>ß</ü></é>','<a><b><c><d><e>deep</e></d></c></b></a>','<rss version="2.0"><channel><title>T</title><item><title>One</title></item><item><title>Two</title></item></channel></rss>','<a><b>x</b><!-- one\n two --></a>'];
save('xml.json',X.map(s=>({input:s,output:xf(s,xo)})));

// 5. HTML by js-beautify
const ho={indent_size:4,indent_inner_html:true,extra_liners:[],wrap_line_length:0,preserve_newlines:true,max_preserve_newlines:0,end_with_newline:false,indent_scripts:'keep'};
const H=['<!DOCTYPE html><html><head><title>T</title><meta charset="utf-8"><link rel="a" href="b"></head><body><div class="a"><p>Hello <b>big</b> world</p><ul><li>One</li><li>Two</li></ul></div></body></html>','<table><tr><td>1</td><td>2</td></tr></table>','<table><thead><tr><th>A</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table>','<div><span>a</span><span>b</span></div>','<div>\n text\n</div>','<ul><li>a<li>b</ul>','<select><option>1</option><option>2</option></select>','<p>a\nb</p>','<pre>  a\n b</pre><hr><p>c</p>','<div><div><div>x</div></div></div>','<h1>Title</h1><p>One   two</p>','<form action="/x"><label>A <input name="a"></label></form>','<dl><dt>a</dt><dd>b</dd></dl>','<div><!-- c --></div>','<p>a &lt; b &amp; c</p>','<div><p>one</p></div><div><p>two</p></div>'];
save('html.json',H.map(s=>({input:s,output:jb.html(s,ho)})));

// 6. Hex and Base64
const D=[Buffer.from('{"a":1}'),Buffer.from('{"name": "Repost", "ok": true}'),all,Buffer.from('é\n\t~\x7f'),Buffer.from('x'.repeat(16)),Buffer.from('x'.repeat(17)),Buffer.alloc(0),Buffer.from([...Array(200).keys()].map(i=>(i*37+11)&255))];
const tmp=path.join(path.dirname(process.argv[1]),'dump.bin');
save('dump.json',D.map(b=>{fs.writeFileSync(tmp,b);const h=execFileSync('hexdump',['-C','-v',tmp]).toString().split('\n').filter(Boolean).slice(0,-1);return {hex:b.toString('hex'),hexdump:h,base64:b.toString('base64').match(/.{1,76}/g)||[]}}));

// 7. Images by file-type
const I={png:'89504e470d0a1a0a0000000d49484452',jpeg:'ffd8ffe000104a464946000101',jpeg2:'ffd8ffdb004300',gif:'47494638396101000100',gif87:'47494638376101000100',webp:'524946462400000057454250565038',wav:'524946462400000057415645666d74',bmp:'424d3a000000000000003600',pdf:'255044462d312e340a25',zip:'504b030414000600080000002100',gz:'1f8b0800000000000003',text:'68656c6c6f',ico:'00000100010010100000'};
save('images.json',Object.values(I).map(h=>({hex:h,mime:(fileType(Buffer.from(h,'hex'))||{}).mime||null})));
