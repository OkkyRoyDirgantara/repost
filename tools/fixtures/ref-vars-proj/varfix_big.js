// node varfix.js <out.json>
const {Property,VariableList}=require('postman-collection');
const SC=['local','data','environment','collection','globals'];
const cases=[];const add=(text,scopes={})=>{const lists=SC.map(s=>new VariableList(null,(scopes[s]||[]).map(([key,value,on])=>on===false?{key,value,disabled:true}:{key,value})));
 const result=String(Property.replaceSubstitutions(text,lists));if(result.length>1500)return false;cases.push({text,...scopes,result});return true};
const E=(...r)=>({environment:r});
add('');add('plain');add('{{a}}');add('{{}}');add('{{}}',E(['','empty']));add('{{a}} {{a}}',E(['a','1']));
add('{{a}}',E(['a','']));add('{{a}}',E(['a','$& $1 $$ \\']));add('{{ a }}{{a }}{{a}}',E(['a','1'],['a ','2'],[' a ','3']));
add('{{\n}}{{é}}{{日本}}',E(['\n','nl'],['é','e'],['日本','jp😀']));add('{{A}}{{a}}',E(['a','1']));
add('{{a}}',{local:[['a','L']],data:[['a','D']],environment:[['a','E']],collection:[['a','C']],globals:[['a','G']]});
add('{{a}}{{b}}{{c}}{{d}}{{e}}',{local:[['a','L']],data:[['a','D'],['b','D']],environment:[['b','E'],['c','E']],collection:[['c','C'],['d','C']],globals:[['d','G'],['e','G']]});
add('{{a}}',{local:[['a','L',false]],data:[['a','D',false]],environment:[['a','E',false]],collection:[['a','C']],globals:[['a','G']]});
add('{{a}}',E(['a','1'],['a','2']));add('{{a}}',E(['a','1'],['a','2',false]));add('{{a}}',E(['a','1',false],['a','2'],['a','3',false]));add('{{a}}',E(['a','1',false]));
add('{{a}}',{environment:[['a','1',false],['a','2',false]],globals:[['a','G']]});
add('{{a-{{b}}}}',E(['b','x'],['a-x','ok']));add('{{a-{{b}}}}',E(['b','x']));add('{{a-{{b}}}}',E(['a-','no']));add('{{{{{{a}}}}}}',E(['a','b'],['b','c'],['c','d']));
add('{{a}}',E(['a','{{b}}'],['b','{{a}}']));add('{{b}}',E(['a','{{b}}'],['b','{{a}}']));add('{{a}}',E(['a','{{a}}']));add('{{a}}',E(['a','x{{a}}y']));
for(const n of [17,18,19,20]){const r=[];for(let i=0;i<n;i++)r.push(['v'+i,i+'{{v'+(i+1)+'}}']);r.push(['v'+n,'end']);add('{{v0}}',E(...r))}
add('{{{a}}}',E(['a','1']));add('{ {{a}} }',E(['a','1']));add('{{a}b}}{{a}}',E(['a','1'],['a}b','no']));add('{{a{b}}',E(['b','1'],['a{b','no']));add('{{a}}}}{{{{a}}',E(['a','1']));
add('{{a}}b}}',E(['a','{{'],['b','joined']));add('{{x{{a}}',E(['a','}}'],['x','joined']));add('{"q":"{{a}}","n":{"m":{{a}}}}',E(['a','1']));
add('{{$guidx}} {{$}} {{guid}}');add('{{$guid}}',{globals:[['$guid','mine']]});add('{{$randomInt}}',E(['$randomInt','off',false],['$randomInt','mine']));
add('{{$randomImageDataUri}} {{$randomImageUrl}}');add('{{$random{{k}}}}',E(['k','ImageUrl']));add('{{u}}',E(['u','{{$randomCatsImage}}']));
add('{{a.b}} {{a[0]}} {{a/b}} {{a:b}} {{a"b}}',E(['a.b','1'],['a[0]','2'],['a/b','3'],['a:b','4'],['a"b','5']));
let seed=99;const rnd=(n)=>{seed=(Math.imul(seed,1103515245)+12345)>>>0;return (seed>>>8)%n};const pick=a=>a[rnd(a.length)];
const P=['{','}','{{','}}','a','b','-','c',' ','{{a}}','{{b}}','{{c}}','{{a-{{b}}}}','{{a'];const N=['a','b','c','a-b','a-c','a-','-','a ',''];
const str=(p,n)=>{let s='';for(let i=rnd(n)+1;i>0;i--)s+=pick(p);return s};
// A value with one variable at most, so that the text can't explode.
const val=()=>{const s=str(P,3);return (s.match(/{{/g)||[]).length>1?pick(['b','c','-','']):s};
while(cases.length<200000){const scopes={};for(const s of SC)if(rnd(3)===0){scopes[s]=[];for(let i=rnd(4)+1;i>0;i--){const r=[pick(N),val()];rnd(4)===0&&r.push(false);scopes[s].push(r)}}
 const text=str(P,8);if(!text.includes('{{')||!Object.keys(scopes).length)continue;add(text,scopes)}
require('fs').writeFileSync(process.argv[2],'{"source":"postman-collection 5.3.1","cases":[\n'+cases.map(c=>JSON.stringify(c)).join(',\n')+'\n]}\n');
console.log(cases.length,cases.filter(c=>c.text!==c.result).length);
