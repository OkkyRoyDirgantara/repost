// The generators of FR-GEN-01 and a few alternatives, with one entry point.
// `convert` always works on its own copy: the cURL generator changes the request.
const { Request } = require('postman-collection/lib/collection/request');
const generators = {
  'curl/cURL': require('postman-code-generators/codegens/curl'),
  'javascript/Fetch': require('postman-code-generators/codegens/js-fetch'),
  'nodejs/Axios': require('postman-code-generators/codegens/nodejs-axios'),
  'python/Requests': require('postman-code-generators/codegens/python-requests'),
  'go/Native': require('postman-code-generators/codegens/golang'),
  'java/OkHttp': require('postman-code-generators/codegens/java-okhttp'),
  'java/Unirest': require('postman-code-generators/codegens/java-unirest'),
  'php/cURL': require('postman-code-generators/codegens/php-curl'),
  'php/Guzzle': require('postman-code-generators/codegens/php-guzzle'),
  'csharp/HttpClient': require('postman-code-generators/codegens/csharp-httpclient'),
  'csharp/RestSharp': require('postman-code-generators/codegens/csharp-restsharp')
};

/** Like JSON.parse, but the generator has to write the text itself if a number would change. */
globalThis.exactJson = (text) => {
  const value = JSON.parse(text);
  for (const [token] of text.matchAll(/"(?:[^"\\]+|\\[^])*"|-?\d[\d.eE+-]*/g)) {
    const digits = token.replace(/[eE].*/, '').replace(/^[-0.]+|\./g, '');
    if (token[0] !== '"' && String(Number(token)) !== token &&
      (digits.length > 15 || !Number.isFinite(Number(token)))) throw new Error('a long number');
  }
  return value;
};

globalThis.codegen = {
  list: () => Object.entries(generators).map(([id, g]) => ({ id, options: g.getOptions() })),
  convert (id, request, options) {
    let out;
    const g = generators[id];
    if (!g) throw new Error(`unknown generator ${id}`);
    g.convert(new Request(JSON.parse(JSON.stringify(request))), options || {}, (error, snippet) => { out = { error, snippet }; });
    if (!out) throw new Error('the generator did not answer');
    if (out.error) throw out.error instanceof Error ? out.error : new Error(String(out.error.message || out.error));
    return out.snippet;
  }
};
