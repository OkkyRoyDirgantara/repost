# Third-party software in script-host

Made by `tools/script-assets/third-party.mjs`. Do not edit: make it again after a change of the
embedded files or of QuickJS. A test compares the hashes and the versions.

The JavaScript is embedded in the program as bytecode, made from these files:

```text
8311b988c4ba000cf2e6ef75db0b6abbd3a7461fdd8c6fb68ca235b46fbd5f2d  bootcode.browser.js
ceef64f9a38f4850c0251b7f042a78f93b9605a93628e0f4a70ddfac3054ac42  codegen.js
68a242377778ec0d28c55c0445d60e28a309b6a79d12b30d9c74bdcd9419d777  uvm-bridge-client.js
5e25e8190da08af70e4ef544849e51c37a95125cacc86d4dbfca46cde9979af4  handlebars.js
```

The Rust crates are not in this list. `cargo tree -p script-host -e normal -f "{p} {l} {r}"`
prints them. The program uses three libraries of macOS that are not part of it: libSystem,
libsandbox and libiconv.

## C code

Built into the program by the crate rquickjs-sys 0.15.0 (MIT).

| Name | Version | Licence | Source |
|---|---|---|---|
| QuickJS-ng | 0.18.0 | MIT | https://github.com/quickjs-ng/quickjs |
| Unicode Character Database | (tables in `libunicode-table.h` of QuickJS-ng) | Unicode-3.0 | https://www.unicode.org/ucd/ |

## JavaScript: the sandbox for scripts (bootcode.browser.js)

Unchanged from the npm package postman-sandbox. The file holds the 119 packages below.

| Name | Version | Licence | Source |
|---|---|---|---|
| @faker-js/faker | 5.5.3 | MIT | https://github.com/Marak/Faker.js |
| @postman/tough-cookie | 4.1.3-postman.1 | BSD-3-Clause | https://github.com/postmanlabs/tough-cookie |
| ajv | 6.12.5 | MIT | https://github.com/ajv-validator/ajv |
| array-filter | 1.0.0 | MIT | https://github.com/juliangruber/array-filter |
| assert | 2.0.0 | MIT | https://github.com/browserify/commonjs-assert |
| assertion-error | 1.1.0 | MIT | https://github.com/chaijs/assertion-error |
| available-typed-arrays | 1.0.2 | MIT | https://github.com/inspect-js/available-typed-arrays |
| backbone | 1.6.0 | MIT | https://github.com/jashkenas/backbone |
| base64-js | 1.5.1 | MIT | https://github.com/beatgammit/base64-js |
| boolbase | 1.0.0 | ISC | https://github.com/fb55/boolbase |
| browser-resolve | 2.0.0 | MIT | https://github.com/browserify/browser-resolve |
| browserify | 16.5.2 | MIT | https://github.com/browserify/browserify |
| buffer | 6.0.3 | MIT | https://github.com/feross/buffer |
| call-bind | 1.0.2 | MIT | https://github.com/ljharb/call-bind |
| chai | 4.4.1 | MIT | https://github.com/chaijs/chai |
| chai-postman | 2.0.1 | Apache-2.0 | https://github.com/postmanlabs/chai-postman |
| charset | 1.0.1 | MIT | https://github.com/node-modules/charset |
| check-error | 1.0.3 | MIT | https://github.com/chaijs/check-error |
| cheerio | 0.22.0 | MIT | https://github.com/cheeriojs/cheerio |
| core-util-is | 1.0.2 | MIT | https://github.com/isaacs/core-util-is |
| crypto-js | 3.3.0 | MIT | https://github.com/brix/crypto-js |
| css-select | 1.2.0 | BSD-2-Clause | https://github.com/fb55/css-select |
| css-what | 2.1.3 | BSD-2-Clause | https://github.com/fb55/css-what |
| csv-parse | 1.2.4 | BSD-3-Clause | https://github.com/wdavidw/node-csv-parse |
| deep-eql | 4.1.3 | MIT | https://github.com/chaijs/deep-eql |
| define-properties | 1.1.3 | MIT | https://github.com/ljharb/define-properties |
| dom-serializer | 0.1.1 | MIT | https://github.com/cheeriojs/dom-renderer |
| domelementtype | 1.3.1 | BSD-2-Clause | https://github.com/fb55/domelementtype |
| domhandler | 2.4.2 | BSD-2-Clause | https://github.com/fb55/DomHandler |
| domutils | 1.5.1 | BSD-2-Clause | https://github.com/FB55/domutils |
| entities | 1.1.2 | BSD-2-Clause | https://github.com/fb55/entities |
| es-abstract | 1.18.0 | MIT | https://github.com/ljharb/es-abstract |
| es6-object-assign | 1.1.0 | MIT | https://github.com/rubennorte/es6-object-assign |
| events | 2.1.0 | MIT | https://github.com/Gozala/events |
| fast-deep-equal | 3.1.3 | MIT | https://github.com/epoberezkin/fast-deep-equal |
| fast-json-stable-stringify | 2.1.0 | MIT | https://github.com/epoberezkin/fast-json-stable-stringify |
| file-type | 3.9.0 | MIT | https://github.com/sindresorhus/file-type |
| foreach | 2.0.5 | MIT | https://github.com/manuelstofer/foreach |
| function-bind | 1.1.2 | MIT | https://github.com/Raynos/function-bind |
| get-func-name | 2.0.2 | MIT | https://github.com/chaijs/get-func-name |
| get-intrinsic | 1.1.1 | MIT | https://github.com/ljharb/get-intrinsic |
| has | 1.0.3 | MIT | https://github.com/tarruda/has |
| has-symbols | 1.0.2 | MIT | https://github.com/inspect-js/has-symbols |
| htmlparser2 | 3.10.1 | MIT | https://github.com/fb55/htmlparser2 |
| http-reasons | 0.1.0 | Apache-2.0 | https://github.com/postmanlabs/http-reasons |
| iconv-lite | 0.6.3 | MIT | https://github.com/ashtuchkin/iconv-lite |
| ieee754 | 1.2.1 | BSD-3-Clause | https://github.com/feross/ieee754 |
| inherits | 2.0.3 | ISC | https://github.com/isaacs/inherits |
| inherits | 2.0.4 | ISC | https://github.com/isaacs/inherits |
| is-arguments | 1.1.0 | MIT | https://github.com/inspect-js/is-arguments |
| is-buffer | 1.1.6 | MIT | https://github.com/feross/is-buffer |
| is-generator-function | 1.0.8 | MIT | https://github.com/ljharb/is-generator-function |
| is-nan | 1.3.2 | MIT | https://github.com/es-shims/is-nan |
| is-typed-array | 1.1.4 | MIT | https://github.com/inspect-js/is-typed-array |
| isarray | 1.0.0 | MIT | https://github.com/juliangruber/isarray |
| jquery | 3.7.1 | MIT | https://github.com/jquery/jquery |
| json-schema-traverse | 0.4.1 | MIT | https://github.com/epoberezkin/json-schema-traverse |
| liquid-json | 0.3.1 | Apache-2.0 | https://github.com/postmanlabs/liquid-json |
| lodash | 4.18.1 | MIT | https://github.com/lodash/lodash |
| lodash.assignin | 4.2.0 | MIT | https://github.com/lodash/lodash |
| lodash.bind | 4.2.1 | MIT | https://github.com/lodash/lodash |
| lodash.defaults | 4.2.0 | MIT | https://github.com/lodash/lodash |
| lodash.filter | 4.6.0 | MIT | https://github.com/lodash/lodash |
| lodash.flatten | 4.4.0 | MIT | https://github.com/lodash/lodash |
| lodash.foreach | 4.5.0 | MIT | https://github.com/lodash/lodash |
| lodash.map | 4.6.0 | MIT | https://github.com/lodash/lodash |
| lodash.merge | 4.6.2 | MIT | https://github.com/lodash/lodash |
| lodash.pick | 4.4.0 | MIT | https://github.com/lodash/lodash |
| lodash.reduce | 4.6.0 | MIT | https://github.com/lodash/lodash |
| lodash.reject | 4.6.0 | MIT | https://github.com/lodash/lodash |
| lodash.some | 4.6.0 | MIT | https://github.com/lodash/lodash |
| lodash3 | 3.10.2 | MIT | https://github.com/lodash/lodash |
| loupe | 2.3.7 | MIT | https://github.com/chaijs/loupe |
| mime | 3.0.0 | MIT | https://github.com/broofa/mime |
| mime-format | 2.0.2 | Apache-2.0 | https://github.com/postmanlabs/mime-format |
| moment | 2.30.1 | MIT | https://github.com/moment/moment |
| nth-check | 1.0.2 | BSD-2-Clause | https://github.com/fb55/nth-check |
| object-is | 1.1.4 | MIT | https://github.com/es-shims/object-is |
| object-keys | 1.1.1 | MIT | https://github.com/ljharb/object-keys |
| os-browserify | 0.3.0 | MIT | https://github.com/CoderPuppy/os-browserify |
| path-browserify | 0.0.1 | MIT | https://github.com/substack/path-browserify |
| pathval | 1.1.1 | MIT | https://github.com/chaijs/pathval |
| postman-collection | 5.3.1 | Apache-2.0 | https://github.com/postmanlabs/postman-collection |
| postman-sandbox | 6.9.0 | Apache-2.0 | https://github.com/postmanlabs/postman-sandbox |
| postman-url-encoder | 3.0.8 | Apache-2.0 | https://github.com/postmanlabs/postman-url-encoder |
| process | 0.11.10 | MIT | https://github.com/shtylman/node-process |
| process-nextick-args | 2.0.1 | MIT | https://github.com/calvinmetcalf/process-nextick-args |
| psl | 1.9.0 | MIT | https://github.com/lupomontero/psl |
| punycode | 1.4.1 | MIT | https://github.com/bestiejs/punycode.js |
| punycode | 2.3.1 | MIT | https://github.com/mathiasbynens/punycode.js |
| querystring-es3 | 0.2.1 | MIT | https://github.com/mike-spainhower/querystring |
| querystringify | 2.2.0 | MIT | https://github.com/unshiftio/querystringify |
| readable-stream | 2.3.7 | MIT | https://github.com/nodejs/readable-stream |
| requires-port | 1.0.0 | MIT | https://github.com/unshiftio/requires-port |
| safe-buffer | 5.1.2 | MIT | https://github.com/feross/safe-buffer |
| safe-buffer | 5.2.1 | MIT | https://github.com/feross/safe-buffer |
| safer-buffer | 2.1.2 | MIT | https://github.com/ChALkeR/safer-buffer |
| sax | 1.2.4 | ISC | https://github.com/isaacs/sax-js |
| semver | 7.7.1 | ISC | https://github.com/npm/node-semver |
| stream-browserify | 2.0.2 | MIT | https://github.com/browserify/stream-browserify |
| string_decoder | 1.1.1 | MIT | https://github.com/nodejs/string_decoder |
| string_decoder | 1.3.0 | MIT | https://github.com/nodejs/string_decoder |
| teleport-javascript | 1.0.0 | ISC | https://github.com/codenirvana/teleport-javascript |
| timers-browserify | 1.4.2 | MIT | https://github.com/jryans/timers-browserify |
| tv4 | 1.3.0 | Public Domain | https://github.com/geraintluff/tv4 |
| type-detect | 4.0.8 | MIT | https://github.com/chaijs/type-detect |
| underscore | 1.13.3 | MIT | https://github.com/jashkenas/underscore |
| uniscope | 3.1.0 | Apache-2.0 | https://github.com/postmanlabs/uniscope |
| universalify | 0.2.0 | MIT | https://github.com/RyanZim/universalify |
| uri-js | 4.4.0 | BSD-2-Clause | https://github.com/garycourt/uri-js |
| url | 0.11.0 | MIT | https://github.com/defunctzombie/node-url |
| url-parse | 1.5.10 | MIT | https://github.com/unshiftio/url-parse |
| util | 0.10.4 | MIT | https://github.com/defunctzombie/node-util |
| util | 0.12.3 | MIT | https://github.com/browserify/node-util |
| util-deprecate | 1.0.2 | MIT | https://github.com/TooTallNate/util-deprecate |
| which-typed-array | 1.1.4 | MIT | https://github.com/inspect-js/which-typed-array |
| xml2js | 0.6.2 | MIT | https://github.com/Leonidas-from-XIV/node-xml2js |
| xmlbuilder | 11.0.1 | MIT | https://github.com/oozcitak/xmlbuilder-js |
| sugar | ("vedge", 2013) | MIT | https://github.com/andrewplummer/Sugar |

`psl` holds a copy of the Public Suffix List, which has a licence of its own: Mozilla Public
License 2.0 (https://mozilla.org/MPL/2.0/). Its source is at https://publicsuffix.org/list/ and
https://github.com/publicsuffix/list.

## JavaScript: messages between the program and the sandbox (uvm-bridge-client.js)

Unchanged from the npm package uvm.

| Name | Version | Licence | Source |
|---|---|---|---|
| flatted | 3.4.3 | ISC | https://github.com/WebReflection/flatted |
| uvm | 4.0.2 | Apache-2.0 | https://github.com/postmanlabs/uvm |

## JavaScript: templates of the visualizer (handlebars.js)

`dist/handlebars.js` of the npm package, unchanged.

| Name | Version | Licence | Source |
|---|---|---|---|
| handlebars | 4.7.10 | MIT | https://github.com/handlebars-lang/handlebars.js |

## JavaScript: code snippets (codegen.js)

**postman-code-generators is changed.** The changes are in
`tools/script-assets/codegen/patches.mjs`, each with its reason. The other packages are unchanged.

| Name | Version | Licence | Source |
|---|---|---|---|
| @faker-js/faker | 5.5.3 | MIT | https://github.com/Marak/Faker.js |
| base64-js | 1.5.1 | MIT | https://github.com/beatgammit/base64-js |
| buffer | 6.0.3 | MIT | https://github.com/feross/buffer |
| iconv-lite | 0.6.3 | MIT | https://github.com/ashtuchkin/iconv-lite |
| ieee754 | 1.2.1 | BSD-3-Clause | https://github.com/feross/ieee754 |
| lodash | 4.18.1 | MIT | https://github.com/lodash/lodash |
| path-browserify | 1.0.1 | MIT | https://github.com/browserify/path-browserify |
| postman-code-generators | 2.1.1 | Apache-2.0 | https://github.com/postmanlabs/code-generators |
| postman-collection | 5.3.1 | Apache-2.0 | https://github.com/postmanlabs/postman-collection |
| postman-url-encoder | 3.0.8 | Apache-2.0 | https://github.com/postmanlabs/postman-url-encoder |
| safe-buffer | 5.2.1 | MIT | https://github.com/feross/safe-buffer |
| safer-buffer | 2.1.2 | MIT | https://github.com/ChALkeR/safer-buffer |
| string_decoder | 1.4.0 | MIT | https://github.com/nodejs/string_decoder |
| uuid | 11.1.1 | MIT | https://github.com/uuidjs/uuid |
| Node.js | (rules of `url.parse`) | MIT | https://github.com/nodejs/node |

## Licence texts

- ajv 6.12.5: Copyright (c) 2015-2017 Evgeny Poberezkin
- assert 2.0.0: Copyright Joyent, Inc. and other Node contributors. All rights reserved.
- assertion-error 1.1.0: Copyright (c) 2013 Jake Luer <jake@qualiancy.com> (http://qualiancy.com)
- available-typed-arrays 1.0.2: Copyright (c) 2020 Inspect JS
- backbone 1.6.0: Copyright (c) 2010-2024 Jeremy Ashkenas, DocumentCloud
- base64-js 1.5.1: Copyright (c) 2014 Jameson Little
- browser-resolve 2.0.0: Copyright (c) 2013-2015 Roman Shtylman <shtylman@gmail.com>
- browserify 16.5.2: Copyright (c) 2010 James Halliday
- buffer 6.0.3: Copyright (c) Feross Aboukhadijeh, and other contributors.
- call-bind 1.0.2: Copyright (c) 2020 Jordan Harband
- chai 4.4.1: Copyright (c) 2017 Chai.js Assertion Library
- check-error 1.0.3: Copyright (c) 2013 Jake Luer <jake@alogicalparadox.com> (http://alogicalparadox.com)
- core-util-is 1.0.2: Copyright Node.js contributors. All rights reserved.
- deep-eql 4.1.3: Copyright (c) 2013 Jake Luer <jake@alogicalparadox.com> (http://alogicalparadox.com)
- define-properties 1.1.3: Copyright (C) 2015 Jordan Harband
- es-abstract 1.18.0: Copyright (C) 2015 Jordan Harband
- es6-object-assign 1.1.0: Copyright (c) 2015-2017 Rubén Norte <rubennorte@gmail.com>
- fast-deep-equal 3.1.3: Copyright (c) 2017 Evgeny Poberezkin
- file-type 3.9.0: Copyright (c) Sindre Sorhus <sindresorhus@gmail.com> (sindresorhus.com)
- foreach 2.0.5: Copyright (c) 2013 Manuel Stofer
- function-bind 1.1.2: Copyright (c) 2013 Raynos.
- get-func-name 2.0.2: Copyright (c) 2013 Jake Luer <jake@alogicalparadox.com> (http://alogicalparadox.com)
- get-intrinsic 1.1.1: Copyright (c) 2020 Jordan Harband
- has 1.0.3: Copyright (c) 2013 Thiago de Arruda
- has-symbols 1.0.2: Copyright (c) 2016 Jordan Harband
- htmlparser2 3.10.1: Copyright 2010, 2011, Chris Winberry <chris@winberry.net>. All rights reserved.
- iconv-lite 0.6.3: Copyright (c) 2011 Alexander Shtuchkin
- is-arguments 1.1.0: Copyright (c) 2014 Jordan Harband
- is-buffer 1.1.6: Copyright (c) Feross Aboukhadijeh
- is-generator-function 1.0.8: Copyright (c) 2014 Jordan Harband
- is-nan 1.3.2: Copyright (c) 2014 Jordan Harband
- is-typed-array 1.1.4: Copyright (c) 2015 Jordan Harband
- jquery 3.7.1: Copyright OpenJS Foundation and other contributors, https://openjsf.org/
- json-schema-traverse 0.4.1: Copyright (c) 2017 Evgeny Poberezkin
- loupe 2.3.7: Copyright (c) 2011-2013 Jake Luer jake@alogicalparadox.com
- mime 3.0.0: Copyright (c) 2010 Benjamin Thomas, Robert Kieffer
- moment 2.30.1: Copyright (c) JS Foundation and other contributors
- object-is 1.1.4: Copyright (c) 2014 Jordan Harband
- object-keys 1.1.1: Copyright (C) 2013 Jordan Harband
- os-browserify 0.3.0: Copyright (c) 2017 CoderPuppy
- pathval 1.1.1: Copyright (c) 2011-2013 Jake Luer jake@alogicalparadox.com
- process 0.11.10: Copyright (c) 2013 Roman Shtylman <shtylman@gmail.com>
- process-nextick-args 2.0.1: Copyright (c) 2015 Calvin Metcalf
- psl 1.9.0: Copyright (c) 2017 Lupo Montero lupomontero@gmail.com
- punycode 1.4.1: Copyright Mathias Bynens <https://mathiasbynens.be/>
- punycode 2.3.1: Copyright Mathias Bynens <https://mathiasbynens.be/>
- querystring-es3 0.2.1: Copyright 2012 Irakli Gozalishvili. All rights reserved.
- querystringify 2.2.0: Copyright (c) 2015 Unshift.io, Arnout Kazemier,  the Contributors.
- requires-port 1.0.0: Copyright (c) 2015 Unshift.io, Arnout Kazemier,  the Contributors.
- safe-buffer 5.1.2: Copyright (c) Feross Aboukhadijeh
- safe-buffer 5.2.1: Copyright (c) Feross Aboukhadijeh
- safer-buffer 2.1.2: Copyright (c) 2018 Nikita Skovoroda <chalkerx@gmail.com>
- type-detect 4.0.8: Copyright (c) 2013 Jake Luer <jake@alogicalparadox.com> (http://alogicalparadox.com)
- underscore 1.13.3: Copyright (c) 2009-2022 Jeremy Ashkenas, Julian Gonggrijp, and DocumentCloud and Investigative Reporters & Editors
- universalify 0.2.0: Copyright (c) 2017, Ryan Zimmerman <opensrc@ryanzim.com>
- url 0.11.0: Copyright Joyent, Inc. and other Node contributors.
- url-parse 1.5.10: Copyright (c) 2015 Unshift.io, Arnout Kazemier,  the Contributors.
- util 0.10.4: Copyright Joyent, Inc. and other Node contributors. All rights reserved.
- util 0.12.3: Copyright Joyent, Inc. and other Node contributors. All rights reserved.
- util-deprecate 1.0.2: Copyright (c) 2014 Nathan Rajlich <nathan@tootallnate.net>
- which-typed-array 1.1.4: Copyright (c) 2015 Jordan Harband
- xml2js 0.6.2: Copyright 2010, 2011, 2012, 2013. All rights reserved.
- xmlbuilder 11.0.1: Copyright (c) 2013 Ozgur Ozcitak
- handlebars 4.7.10: Copyright (C) 2011-2019 by Yehuda Katz
- path-browserify 1.0.1: Copyright (c) 2013 James Halliday
- uuid 11.1.1: Copyright (c) 2010-2020 Robert Kieffer and other contributors
- QuickJS-ng 0.18.0: Copyright (c) 2017-2026 Fabrice Bellard; Copyright (c) 2017-2024 Charlie Gordon; Copyright (c) 2023-2026 Ben Noordhuis; Copyright (c) 2023-2026 Saúl Ibarra Corretgé
- @faker-js/faker 5.5.3: its authors (the package has no licence file)
- cheerio 0.22.0: Matt Mueller (mat.io) (the package has no licence file)
- sugar ("vedge", 2013): Copyright (c) 2013 Andrew Plummer (the package has no licence file)
- Node.js (rules of `url.parse`): Copyright Joyent, Inc. and other Node contributors (written again in `codegen/url.js`)

```text
The MIT License (MIT)


Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

- lodash 4.18.1: Copyright OpenJS Foundation and other contributors <https://openjsf.org/>
- lodash.assignin 4.2.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.bind 4.2.1: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.defaults 4.2.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.filter 4.6.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.flatten 4.4.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.foreach 4.5.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.map 4.6.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.merge 4.6.2: Copyright OpenJS Foundation and other contributors <https://openjsf.org/>
- lodash.pick 4.4.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.reduce 4.6.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.reject 4.6.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>
- lodash.some 4.6.0: Copyright jQuery Foundation and other contributors <https://jquery.org/>

```text
Based on Underscore.js, copyright Jeremy Ashkenas,
DocumentCloud and Investigative Reporters & Editors <http://underscorejs.org/>

This software consists of voluntary contributions made by many
individuals. For exact contribution history, see the revision history
available at https://github.com/lodash/lodash

The following license applies to all parts of this software except as
documented below:

====

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

====

Copyright and related rights for sample code are waived via CC0. Sample
code is defined as all source code displayed within the prose of the
documentation.

CC0: http://creativecommons.org/publicdomain/zero/1.0/

====

Files located in the node_modules and vendor directories are externally
maintained libraries used by this software which have their own
licenses; we recommend you read them, as their terms may differ from the
terms above.
```

- chai-postman 2.0.1
- http-reasons 0.1.0
- liquid-json 0.3.1
- mime-format 2.0.2
- postman-collection 5.3.1
- postman-sandbox 6.9.0
- postman-url-encoder 3.0.8
- uniscope 3.1.0
- uvm 4.0.2
- postman-code-generators 2.1.1

```text
Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

   1. Definitions.

      "License" shall mean the terms and conditions for use, reproduction,
      and distribution as defined by Sections 1 through 9 of this document.

      "Licensor" shall mean the copyright owner or entity authorized by
      the copyright owner that is granting the License.

      "Legal Entity" shall mean the union of the acting entity and all
      other entities that control, are controlled by, or are under common
      control with that entity. For the purposes of this definition,
      "control" means (i) the power, direct or indirect, to cause the
      direction or management of such entity, whether by contract or
      otherwise, or (ii) ownership of fifty percent (50%) or more of the
      outstanding shares, or (iii) beneficial ownership of such entity.

      "You" (or "Your") shall mean an individual or Legal Entity
      exercising permissions granted by this License.

      "Source" form shall mean the preferred form for making modifications,
      including but not limited to software source code, documentation
      source, and configuration files.

      "Object" form shall mean any form resulting from mechanical
      transformation or translation of a Source form, including but
      not limited to compiled object code, generated documentation,
      and conversions to other media types.

      "Work" shall mean the work of authorship, whether in Source or
      Object form, made available under the License, as indicated by a
      copyright notice that is included in or attached to the work
      (an example is provided in the Appendix below).

      "Derivative Works" shall mean any work, whether in Source or Object
      form, that is based on (or derived from) the Work and for which the
      editorial revisions, annotations, elaborations, or other modifications
      represent, as a whole, an original work of authorship. For the purposes
      of this License, Derivative Works shall not include works that remain
      separable from, or merely link (or bind by name) to the interfaces of,
      the Work and Derivative Works thereof.

      "Contribution" shall mean any work of authorship, including
      the original version of the Work and any modifications or additions
      to that Work or Derivative Works thereof, that is intentionally
      submitted to Licensor for inclusion in the Work by the copyright owner
      or by an individual or Legal Entity authorized to submit on behalf of
      the copyright owner. For the purposes of this definition, "submitted"
      means any form of electronic, verbal, or written communication sent
      to the Licensor or its representatives, including but not limited to
      communication on electronic mailing lists, source code control systems,
      and issue tracking systems that are managed by, or on behalf of, the
      Licensor for the purpose of discussing and improving the Work, but
      excluding communication that is conspicuously marked or otherwise
      designated in writing by the copyright owner as "Not a Contribution."

      "Contributor" shall mean Licensor and any individual or Legal Entity
      on behalf of whom a Contribution has been received by Licensor and
      subsequently incorporated within the Work.

   2. Grant of Copyright License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      copyright license to reproduce, prepare Derivative Works of,
      publicly display, publicly perform, sublicense, and distribute the
      Work and such Derivative Works in Source or Object form.

   3. Grant of Patent License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      (except as stated in this section) patent license to make, have made,
      use, offer to sell, sell, import, and otherwise transfer the Work,
      where such license applies only to those patent claims licensable
      by such Contributor that are necessarily infringed by their
      Contribution(s) alone or by combination of their Contribution(s)
      with the Work to which such Contribution(s) was submitted. If You
      institute patent litigation against any entity (including a
      cross-claim or counterclaim in a lawsuit) alleging that the Work
      or a Contribution incorporated within the Work constitutes direct
      or contributory patent infringement, then any patent licenses
      granted to You under this License for that Work shall terminate
      as of the date such litigation is filed.

   4. Redistribution. You may reproduce and distribute copies of the
      Work or Derivative Works thereof in any medium, with or without
      modifications, and in Source or Object form, provided that You
      meet the following conditions:

      (a) You must give any other recipients of the Work or
          Derivative Works a copy of this License; and

      (b) You must cause any modified files to carry prominent notices
          stating that You changed the files; and

      (c) You must retain, in the Source form of any Derivative Works
          that You distribute, all copyright, patent, trademark, and
          attribution notices from the Source form of the Work,
          excluding those notices that do not pertain to any part of
          the Derivative Works; and

      (d) If the Work includes a "NOTICE" text file as part of its
          distribution, then any Derivative Works that You distribute must
          include a readable copy of the attribution notices contained
          within such NOTICE file, excluding those notices that do not
          pertain to any part of the Derivative Works, in at least one
          of the following places: within a NOTICE text file distributed
          as part of the Derivative Works; within the Source form or
          documentation, if provided along with the Derivative Works; or,
          within a display generated by the Derivative Works, if and
          wherever such third-party notices normally appear. The contents
          of the NOTICE file are for informational purposes only and
          do not modify the License. You may add Your own attribution
          notices within Derivative Works that You distribute, alongside
          or as an addendum to the NOTICE text from the Work, provided
          that such additional attribution notices cannot be construed
          as modifying the License.

      You may add Your own copyright statement to Your modifications and
      may provide additional or different license terms and conditions
      for use, reproduction, or distribution of Your modifications, or
      for any such Derivative Works as a whole, provided Your use,
      reproduction, and distribution of the Work otherwise complies with
      the conditions stated in this License.

   5. Submission of Contributions. Unless You explicitly state otherwise,
      any Contribution intentionally submitted for inclusion in the Work
      by You to the Licensor shall be under the terms and conditions of
      this License, without any additional terms or conditions.
      Notwithstanding the above, nothing herein shall supersede or modify
      the terms of any separate license agreement you may have executed
      with Licensor regarding such Contributions.

   6. Trademarks. This License does not grant permission to use the trade
      names, trademarks, service marks, or product names of the Licensor,
      except as required for reasonable and customary use in describing the
      origin of the Work and reproducing the content of the NOTICE file.

   7. Disclaimer of Warranty. Unless required by applicable law or
      agreed to in writing, Licensor provides the Work (and each
      Contributor provides its Contributions) on an "AS IS" BASIS,
      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
      implied, including, without limitation, any warranties or conditions
      of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
      PARTICULAR PURPOSE. You are solely responsible for determining the
      appropriateness of using or redistributing the Work and assume any
      risks associated with Your exercise of permissions under this License.

   8. Limitation of Liability. In no event and under no legal theory,
      whether in tort (including negligence), contract, or otherwise,
      unless required by applicable law (such as deliberate and grossly
      negligent acts) or agreed to in writing, shall any Contributor be
      liable to You for damages, including any direct, indirect, special,
      incidental, or consequential damages of any character arising as a
      result of this License or out of the use or inability to use the
      Work (including but not limited to damages for loss of goodwill,
      work stoppage, computer failure or malfunction, or any and all
      other commercial damages or losses), even if such Contributor
      has been advised of the possibility of such damages.

   9. Accepting Warranty or Additional Liability. While redistributing
      the Work or Derivative Works thereof, You may choose to offer,
      and charge a fee for, acceptance of support, warranty, indemnity,
      or other liability obligations and/or rights consistent with this
      License. However, in accepting such obligations, You may act only
      on Your own behalf and on Your sole responsibility, not on behalf
      of any other Contributor, and only if You agree to indemnify,
      defend, and hold each Contributor harmless for any liability
      incurred by, or claims asserted against, such Contributor by reason
      of your accepting any such warranty or additional liability.

   END OF TERMS AND CONDITIONS

   APPENDIX: How to apply the Apache License to your work.

      To apply the Apache License to your work, attach the following
      boilerplate notice, with the fields enclosed by brackets "{}"
      replaced with your own identifying information. (Don't include
      the brackets!)  The text should be enclosed in the appropriate
      comment syntax for the file format. We also recommend that a
      file or class name and description of purpose be included on the
      same "printed page" as the copyright notice for easier
      identification within third-party archives.

   Copyright 2017 Postdot Technologies Pvt. Ltd.

   Licensed under the Apache License, Version 2.0 (the "License");
   you may not use this file except in compliance with the License.
   You may obtain a copy of the License at

       http://www.apache.org/licenses/LICENSE-2.0

   Unless required by applicable law or agreed to in writing, software
   distributed under the License is distributed on an "AS IS" BASIS,
   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
   See the License for the specific language governing permissions and
   limitations under the License.
```

- css-select 1.2.0: Copyright (c) Felix Böhm
- css-what 2.1.3: Copyright (c) Felix Böhm
- domelementtype 1.3.1: Copyright (c) Felix Böhm
- domhandler 2.4.2: Copyright (c) Felix Böhm
- domutils 1.5.1: Copyright (c) Felix Böhm
- entities 1.1.2: Copyright (c) Felix Böhm
- nth-check 1.0.2: Copyright (c) Felix Böhm

```text
All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

THIS IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS,
EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

- inherits 2.0.3: Copyright (c) Isaac Z. Schlueter
- inherits 2.0.4: Copyright (c) Isaac Z. Schlueter
- semver 7.7.1: Copyright (c) Isaac Z. Schlueter and Contributors
- teleport-javascript 1.0.0: Copyright (c) 2019, Udit Vasu, @codenirvana
- flatted 3.4.3: Copyright (c) 2018-2020, Andrea Giammarchi, @WebReflection
- boolbase 1.0.0: Felix Boehm (the package has no licence file)

```text
The ISC License


Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR
OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
PERFORMANCE OF THIS SOFTWARE.
```

- readable-stream 2.3.7: Copyright Node.js contributors. All rights reserved.; Copyright Joyent, Inc. and other Node contributors. All rights reserved.
- string_decoder 1.1.1: Copyright Node.js contributors. All rights reserved.; Copyright Joyent, Inc. and other Node contributors. All rights reserved.
- string_decoder 1.3.0: Copyright Node.js contributors. All rights reserved.; Copyright Joyent, Inc. and other Node contributors. All rights reserved.
- string_decoder 1.4.0: Copyright Node.js contributors. All rights reserved.; Copyright Joyent, Inc. and other Node contributors. All rights reserved.

```text
Node.js is licensed for use as follows:

"""

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to
deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
IN THE SOFTWARE.
"""

This license applies to parts of Node.js originating from the
https://github.com/joyent/node repository:

"""
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to
deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
IN THE SOFTWARE.
"""
```

- array-filter 1.0.0: Copyright (c) 2013 Julian Gruber &lt;julian@juliangruber.com&gt;
- events 2.1.0: Copyright Joyent, Inc. and other Node contributors.
- isarray 1.0.0: Copyright (c) 2013 Julian Gruber &lt;julian@juliangruber.com&gt;

```text
(MIT)


Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

- fast-json-stable-stringify 2.1.0: Copyright (c) 2017 Evgeny Poberezkin; Copyright (c) 2013 James Halliday
- path-browserify 0.0.1
- stream-browserify 2.0.2: Copyright (c) James Halliday

```text
This software is released under the MIT license:


Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

- @postman/tough-cookie 4.1.3-postman.1: Copyright (c) 2015, Salesforce.com, Inc.

```text
All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of Salesforce.com nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

- charset 1.0.1: Copyright (C) 2012 - 2015 fengmk2 <fengmk2@gmail.com>; Copyright (c) node-modules and other contributors

```text
This software is licensed under the MIT License.


Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

- crypto-js 3.3.0: Copyright (c) 2009-2013 Jeff Mott; Copyright (c) 2013-2016 Evan Vosberg

```text
# License

[The MIT License (MIT)](http://opensource.org/licenses/MIT)


Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

- csv-parse 1.2.4: Copyright (c) 2011, SARL Adaltas.

```text
Software License Agreement (BSD License)
========================================


All rights reserved.

Redistribution and use of this software in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

-   Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

-   Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

-   Neither the name of SARL Adaltas nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission of the SARL Adaltas.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

- dom-serializer 0.1.1: Copyright (c) 2014 The cheeriojs contributors

```text
License

(The MIT License)


Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the 'Software'), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

- ieee754 1.2.1: Copyright 2008 Fair Oaks Labs, Inc.

```text
Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

- lodash3 3.10.2: Copyright 2012-2015 The Dojo Foundation <http://dojofoundation.org/>

```text
Based on Underscore.js, copyright 2009-2015 Jeremy Ashkenas,
DocumentCloud and Investigative Reporters & Editors <http://underscorejs.org/>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

- sax 1.2.4: Copyright (c) Isaac Z. Schlueter and Contributors; Copyright Mathias Bynens <https://mathiasbynens.be/>

```text
The ISC License


Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR
IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

====

`String.fromCodePoint` by Mathias Bynens used according to terms of MIT
License, as follows:


    Permission is hereby granted, free of charge, to any person obtaining
    a copy of this software and associated documentation files (the
    "Software"), to deal in the Software without restriction, including
    without limitation the rights to use, copy, modify, merge, publish,
    distribute, sublicense, and/or sell copies of the Software, and to
    permit persons to whom the Software is furnished to do so, subject to
    the following conditions:

    The above copyright notice and this permission notice shall be
    included in all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
    EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
    MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
    NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
    LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
    OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
    WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

- timers-browserify 1.4.2: Copyright © 2012 J. Ryan Stinnett <jryans@gmail.com>; Copyright Joyent, Inc. and other Node contributors. All rights reserved.

```text
# timers-browserify

This project uses the [MIT](http://jryans.mit-license.org/) license:


    Permission is hereby granted, free of charge, to any person obtaining a
    copy of this software and associated documentation files (the “Software”),
    to deal in the Software without restriction, including without limitation
    the rights to use, copy, modify, merge, publish, distribute, sublicense,
    and/or sell copies of the Software, and to permit persons to whom the
    Software is furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in
    all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
    FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
    DEALINGS IN THE SOFTWARE.

# lib/node

The `lib/node` directory borrows files from joyent/node which uses the following license:

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to
    deal in the Software without restriction, including without limitation the
    rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
    sell copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in
    all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
    FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
    IN THE SOFTWARE.
```

- tv4 1.3.0

```text
/*
Author: Geraint Luff and others
Year: 2013

This code is released into the "public domain" by its author(s).  Anybody may use, alter and distribute the code without restriction.  The author makes no guarantees, and takes no liability of any kind for use of this code.

If you find a bug or make an improvement, it would be courteous to let the author know, but it is not compulsory.
*/
```

- uri-js 4.4.0: Copyright 2011 Gary Court. All rights reserved.

```text
Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1.	Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2.	Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY GARY COURT "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL GARY COURT OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

The views and conclusions contained in the software and documentation are those of the authors and should not be interpreted as representing official policies, either expressed or implied, of Gary Court.
```

- Unicode Character Database (tables in `libunicode-table.h` of QuickJS-ng): Copyright © 1991-2023 Unicode, Inc.

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE


NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```
