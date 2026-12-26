// Writes crates/core/src/dynamic/tables.rs from faker 5.5.3 and the SDK.
const fs=require('fs');const f=require('@faker-js/faker/locale/en');const d=f.definitions;
const root='./node_modules/@faker-js/faker/';const iban=require(root+'lib/iban.js');
const src=fs.readFileSync('./node_modules/postman-collection/lib/superstring/dynamic-variables.js','utf8');
const grab=(n)=>eval(src.slice(src.indexOf('[',src.indexOf(n+' = [')),src.indexOf(']',src.indexOf(n+' = ['))+1));
const ua=fs.readFileSync(root+'vendor/user-agent.js','utf8');
const langs=eval(ua.slice(ua.indexOf("['AB'"),ua.indexOf(']',ua.indexOf("['AB'"))+1));
const names=[...d.name.first_name,...d.name.last_name];console.error('odd names',names.filter(x=>/[^\w.'\- ]/.test(x)));
const q=(s)=>{if(/[\\"\x00-\x1f]/.test(s))throw s;return '"'+s+'"'};
let out=`//! Word tables for the dynamic variables.
//!
//! From faker.js 5.5.3, package \`@faker-js/faker\`, MIT licence:
//! Copyright (c) 2020 Marak Squires. It uses data from
//! <https://github.com/stympy/faker/>, Copyright (c) 2007-2010 Benjamin Curtis, and
//! <http://search.cpan.org/~jasonk/Data-Faker-0.07/>, Copyright 2004-2005 by Jason Kohles.
//! \`LOCALES\` and \`DIRECTORIES\` are from \`postman-collection\` 5.3.1, Apache-2.0.
//! The full licence texts are in \`crates/core/THIRD-PARTY.md\`.
//!
//! The order matters: with the same random numbers we pick the same word as the SDK.

pub type Words = &'static [&'static str];
`;
const wrap=(items)=>{let lines=[],cur='   ';for(const i of items){if((cur+' '+i+',').length>100){lines.push(cur);cur='   '}cur+=' '+i+','}lines.push(cur);return lines.join('\n')};
const words=(n,a)=>{out+=`\npub static ${n}: Words = &[\n${wrap(a.map(q))}\n];\n`};
const list=(n,t,a)=>{out+=`\npub static ${n}: &[${t}] = &[\n${wrap(a)}\n];\n`};
const n=d.name,a=d.address,c=d.commerce,co=d.company,db=d.database,h=d.hacker;
words('FIRST_NAME',n.first_name);words('MALE_FIRST_NAME',n.male_first_name);words('FEMALE_FIRST_NAME',n.female_first_name);
words('LAST_NAME',n.last_name);words('NAME_PREFIX',n.prefix);words('NAME_SUFFIX',n.suffix);
words('JOB_DESCRIPTOR',n.title.descriptor);words('JOB_AREA',n.title.level);words('JOB_TYPE',n.title.job);
words('CITY_NAME',a.city_name);words('CITY_PREFIX',a.city_prefix);words('CITY_SUFFIX',a.city_suffix);words('STREET_SUFFIX',a.street_suffix);
words('COUNTY',a.county);words('COUNTRY',a.country);words('COUNTRY_CODE',a.country_code);words('STATE',a.state);
words('COLOR',c.color);words('DEPARTMENT',c.department);words('PRODUCT_ADJECTIVE',c.product_name.adjective);words('PRODUCT_MATERIAL',c.product_name.material);words('PRODUCT',c.product_name.product);
words('COMPANY_SUFFIX',co.suffix);words('CATCH_PHRASE_ADJECTIVE',co.adjective);words('CATCH_PHRASE_DESCRIPTOR',co.descriptor);words('CATCH_PHRASE_NOUN',co.noun);
words('BS_ADJECTIVE',co.bs_adjective);words('BS_BUZZ',co.bs_verb);words('BS_NOUN',co.bs_noun);
words('DATABASE_COLUMN',db.column);words('DATABASE_TYPE',db.type);words('DATABASE_COLLATION',db.collation);words('DATABASE_ENGINE',db.engine);
words('MONTH',d.date.month.wide);words('WEEKDAY',d.date.weekday.wide);
words('ACCOUNT_TYPE',d.finance.account_type);words('TRANSACTION_TYPE',d.finance.transaction_type);
out+='\n/// Name, code and symbol. Many symbols are empty.';
list('CURRENCY',"(&str, &str, &str)",Object.entries(d.finance.currency).map(([k,v])=>`(${q(k)}, ${q(v.code)}, ${q(v.symbol)})`));
out+='\n/// Country and the parts of its account number: `a` letters, `n` digits, `c` both.';
list('IBAN',"(&str, &[(char, usize)])",iban.formats.map(x=>`(${q(x.country)}, &[${x.bban.map(b=>`('${b.type}', ${b.count})`).join(', ')}])`));
words('ISO3166',iban.iso3166);
words('HACKER_ABBREVIATION',h.abbreviation);words('HACKER_ADJECTIVE',h.adjective);words('HACKER_NOUN',h.noun);words('HACKER_VERB',h.verb);words('HACKER_INGVERB',h.ingverb);words('HACKER_PHRASE',h.phrase);
words('DOMAIN_SUFFIX',d.internet.domain_suffix);words('FREE_EMAIL',d.internet.free_email);words('EXAMPLE_EMAIL',d.internet.example_email);
words('USER_AGENT_LANGUAGE',langs);words('LOREM',d.lorem.words);
const m=d.system.mimeTypes;const types=[...new Set(Object.keys(m).map(k=>k.split('/')[0]))];
const ext=[...new Set(Object.values(m).flatMap(v=>v.extensions instanceof Array?v.extensions:[]))];
words('MIME_TYPE',Object.keys(m));words('FILE_TYPE',types);words('FILE_EXTENSION',ext);
const common=["application/pdf","audio/mpeg","audio/wav","image/png","image/jpeg","image/gif","video/mp4","video/mpeg","text/html"];
out+='\n/// One list for each common MIME type.';
list('COMMON_FILE_EXTENSION','Words',common.map(k=>`&[${m[k].extensions.map(q).join(', ')}]`));
words('LOCALE',grab('LOCALES'));words('DIRECTORY',grab('DIRECTORY_PATHS'));
out=out.replace('`LOCALES` and `DIRECTORIES`','`LOCALE` and `DIRECTORY`');
fs.writeFileSync(process.argv[2],out);
console.error(langs.length,types,ext.length,grab('LOCALES').length,grab('DIRECTORY_PATHS').length);
