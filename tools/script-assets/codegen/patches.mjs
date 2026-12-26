// Changes to postman-code-generators 2.1.1, applied while it is bundled.
//
// Most of them close a hole: the generators put some values into the snippet without escaping
// them, so a request from somebody else could run a command on the computer where the snippet is
// pasted. The others make a snippet send what the request says. `reference.mjs` lists
// every example whose snippet is no longer the one of the original package.
//
// `find` must be in the file exactly `times` times (default 1), else the build stops.

/** Line breaks would end the string literal, and the snippet would not compile. */
const lineBreaks = (file, find) => ({
  file,
  find,
  replace: `${find}.replace(/\\n/g, '\\\\n').replace(/\\r/g, '\\\\r')`,
  why: 'line breaks inside a string literal'
});

const queryValue = (file, encode = 'self.encodeParam') => ({
  file,
  find: `return result + ${encode}(param.key) + '=' + ${encode}(param.value);`,
  replace: `return result + ${encode}(param.key ?? '') +
          (param.value === null ? '' : '=' + ${encode}(param.value));`,
  why: 'a query parameter without a value, or an empty one as in "?&a=b", was sent as "null"'
});

/** `exactJson` (entry.js) refuses a body with a number that JavaScript would change. */
const exactBody = (file, text = 'body') => ({
  file,
  find: `let jsonBody = JSON.parse(${text});`,
  replace: `let jsonBody = exactJson(${text});`,
  why: 'long numbers were changed'
});

export default [
  // cURL
  {
    file: 'curl/lib/index.js',
    find: 'sanitizedBody = JSON.stringify(JSON.parse(sanitizedBody));',
    replace: `JSON.parse(sanitizedBody);
                sanitizedBody = sanitize(rawBody.replace(/("(?:[^"\\\\]+|\\\\[^])*")|\\s+/g,
                  (_, text) => { return text || ''; }), trim, quoteType);`,
    why: 'a quote written as \\u0027 ended the argument; long numbers were changed'
  },
  {
    file: 'curl/lib/index.js',
    find: `\${sanitize(\`@"\${sanitize(data.src, trim, '"', true)}"\`, trim, quoteType, quoteType === '"')}\`;`,
    replace: `\${sanitize(\`@"\${sanitizeForm(data.src, trim)}"\`, trim, quoteType, quoteType === '"')}\`;
                  if (data.contentType) {
                    snippet += \`;type=\${sanitize(data.contentType, false, quoteType)}\`;
                  }`,
    why: 'curl reads only \\\\ and \\" as escapes; the content type of a file was left out'
  },
  {
    file: 'curl/lib/index.js',
    find: `\`"\${sanitize(data.value, trim, '"', true)}"\``,
    replace: '`"${sanitizeForm(data.value, trim)}"`',
    why: 'curl reads only \\\\ and \\" as escapes'
  },
  {
    file: 'curl/lib/index.js',
    find: 'snippet += `;type=${data.contentType}`;',
    replace: 'snippet += `;type=${sanitize(data.contentType, false, quoteType)}`;',
    why: 'not escaped'
  },
  {
    file: 'curl/lib/index.js',
    find: "snippet += indent + (format ? '--data-binary' : '-d');",
    replace: "snippet += indent + '--data-binary';",
    why: '-d takes the line breaks out of a file'
  },
  {
    file: 'curl/lib/index.js',
    find: '@${sanitize(body[body.mode].src, trim)}',
    replace: '@${sanitize(body[body.mode].src, trim, quoteType)}',
    why: 'not escaped'
  },
  {
    file: 'curl/lib/index.js',
    find: 'var self;',
    replace: `var self;
// Inside the quotes of a form field, curl knows only these two escapes.
const sanitizeForm = (value, trim) => {
  return typeof value === 'string' ? (trim ? value.trim() : value).replace(/[\\\\"]/g, '\\\\$&') : '';
};`,
    why: 'used above'
  },
  queryValue('curl/lib/util.js'),
  ...['domain', 'username', 'password'].map((name) => ({
    file: 'curl/lib/util.js',
    find: `self.sanitize(${name}, true, quoteType)`,
    replace: `self.sanitize(${name}, false, quoteType)`,
    why: 'the spaces around a password belong to it'
  })),

  // JavaScript
  exactBody('js-fetch/lib/index.js'),
  exactBody('nodejs-axios/lib/parseRequest.js'),
  {
    file: 'js-fetch/lib/index.js',
    find: 'fileInput.files[0], "${fileName}");',
    replace: 'fileInput.files[0], "${sanitize(fileName)}");',
    why: 'not escaped'
  },
  {
    file: 'nodejs-axios/lib/parseRequest.js',
    find: "`fs.createReadStream('${data.src}')`;",
    replace: "`fs.createReadStream('${sanitize(data.src)}')` +\n" +
      "          (data.contentType ? `, {contentType: '${sanitize(data.contentType)}'}` : '');",
    why: 'not escaped; the content type of a file was left out'
  },
  {
    file: 'nodejs-axios/lib/parseRequest.js',
    find: "query: \\`${query ? query.trim() : ''}\\`",
    replace: "query: \\`${query ? query.trim().replace(/[\\\\`]|\\$\\{/g, '\\\\$&').replace(/\\r/g, '\\\\r') : ''}\\`",
    why: 'not escaped'
  },

  // Python
  exactBody('python-requests/lib/util/parseBody.js', 'request.body[request.body.mode]'),
  {
    file: 'python-requests/lib/util/parseBody.js',
    find: `bodyFileMap = _.map(_.filter(enabledBodyList, {'type': 'file'}), function (value) {`,
    replace: `bodyFileMap = _.map(enabledBodyList, function (value) {
            if (value.type !== 'file') {
              const text = (part) => { return sanitize(part, request.body.mode, bodyTrim); };
              return \`\${indentation}('\${text(value.key)}',(None,'\${text(value.value)}'\` +
                \`\${value.contentType ? \`,'\${text(value.contentType)}'\` : ''}))\`;
            }`,
    why: 'without a file the form was sent as application/x-www-form-urlencoded; with one the ' +
      'fields lost their order, their content type and all but the last of equal names'
  },
  {
    file: 'python-requests/lib/util/parseBody.js',
    find: "`payload = {${bodyDataMap.join(',\\n')}}\\nfiles=",
    replace: "`payload = {}\\nfiles=",
    why: 'see above'
  },
  {
    file: 'python-requests/lib/util/parseBody.js',
    find: "('${value.key}',('${filesrc.split('/')[filesrc.split('/').length - 1]}'",
    replace: "('${sanitize(value.key, request.body.mode, bodyTrim)}',(" +
      "'${sanitize(filesrc.split('/')[filesrc.split('/').length - 1], request.body.mode)}'",
    why: 'not escaped'
  },
  {
    file: 'python-requests/lib/util/parseBody.js',
    find: 'contentType = contentTypeHeaderMap[fileType];',
    replace: `contentType = value.contentType ||
                (Object.hasOwn(contentTypeHeaderMap, fileType) && contentTypeHeaderMap[fileType]);`,
    why: 'the content type of a file was left out; a file named "x.constructor"'
  },
  {
    file: 'python-requests/lib/util/parseBody.js',
    find: "`'${contentType}'))`",
    replace: "`'${sanitize(contentType, request.body.mode)}'))`",
    why: 'not escaped'
  },
  {
    file: 'python-requests/lib/util/sanitize.js',
    find: "return inputString.replace(/\\\\/g, '\\\\\\\\').replace(/'/g, '\\\\\\'')",
    replace: "return inputString.replace(/\\\\/g, '\\\\\\\\').replace(/'/g, '\\\\\\'')" +
      ".replace(/\\n/g, '\\\\n').replace(/\\r/g, '\\\\r')",
    times: 3,
    why: 'line breaks inside a string literal'
  },

  {
    file: 'python-requests/lib/python-requests.js',
    find: ', timeout=${options.requestTimeout}`',
    replace: ', timeout=${options.requestTimeout / 1000}`',
    why: 'the option is in milliseconds, Python wants seconds'
  },

  // Go
  {
    file: 'golang/lib/index.js',
    find: '"${data.src}"',
    replace: '"${sanitize(data.src)}"',
    times: 2,
    why: 'not escaped'
  },
  {
    file: 'golang/lib/index.js',
    find: '"${data.contentType}"',
    replace: '"${sanitize(data.contentType)}"',
    why: 'not escaped'
  },
  {
    file: 'golang/lib/index.js',
    find: 'headerSnippet += `${indent}req.Header.Add(',
    replace: "headerSnippet += header.key.toLowerCase() === 'host' ?\n" +
      '        `${indent}req.Host = "${sanitize(header.value)}"\\n` : `${indent}req.Header.Add(',
    why: 'Go ignores a Host header'
  },
  {
    file: 'golang/lib/index.js',
    find: 'name=\\\\"${sanitize(data.key, trim)}',
    replace: 'name=\\\\"${sanitize(data.key, trim).replace(/\\\\"/g, "%22")}',
    why: 'a quote in the name of a field ended the name'
  },
  {
    file: 'golang/lib/index.js',
    find: 'sanitize(data.key, trim)',
    replace: 'sanitize(data.key.replace(/\\r/g, "%0D").replace(/\\n/g, "%0A"), trim)',
    times: 3,
    why: 'a line break in the name of a field ended the header of the part'
  },
  {
    file: 'golang/lib/util.js',
    find: ".replace(/\\r/g, '\\\\r');",
    replace: ".replace(/\\r/g, '\\\\r').replace(/\\ufeff/g, '\\\\ufeff').replace(/\\0/g, '\\\\x00');",
    why: 'Go does not compile a file with these characters'
  },
  {
    file: 'golang/lib/util.js',
    find: ".replace(/\\r/g, '`+\"\\r\"+`');",
    replace: ".replace(/\\r/g, '`+\"\\\\r\"+`')" +
      ".replace(/\\ufeff/g, '`+\"\\\\ufeff\"+`').replace(/\\0/g, '`+\"\\\\x00\"+`');",
    why: 'see above, and the file had the carriage return itself, which some editors change'
  },
  queryValue('golang/lib/util.js'),

  // Java
  {
    file: 'java-okhttp/lib/okhttp.js',
    find: '.setConnectTimeout(${options.requestTimeout}, TimeUnit.MILLISECONDS)',
    replace: '.callTimeout(${options.requestTimeout}, java.util.concurrent.TimeUnit.MILLISECONDS)',
    why: 'the builder of OkHttp has no setConnectTimeout, and the import was missing'
  },
  {
    file: 'java-okhttp/lib/okhttp.js',
    find: 'MediaType.parse("${parseRequest.parseContentType(request)}")',
    replace: 'MediaType.parse("${sanitize(parseRequest.parseContentType(request))}")',
    why: 'not escaped'
  },
  {
    file: 'java-okhttp/lib/parseRequest.js',
    find: 'MediaType.parse("${data.contentType}")',
    replace: 'MediaType.parse("${sanitize(data.contentType)}")',
    why: 'not escaped'
  },
  lineBreaks('java-okhttp/lib/util.js', "inputString.replace(/\\\\/g, '\\\\\\\\').replace(/\"/g, '\\\\\"')"),
  lineBreaks('java-unirest/lib/util.js', "inputString.replace(/\\\\/g, '\\\\\\\\').replace(/\"/g, '\\\\\"')"),
  queryValue('java-unirest/lib/parseRequest.js', 'encodeParam'),

  // PHP
  {
    file: 'php-guzzle/lib/phpGuzzle.js',
    find: 'return request.url.toString();',
    replace: 'return sanitizeString(request.url.toString());',
    why: 'not escaped'
  },
  queryValue('php-curl/lib/util/sanitize.js'),
  {
    file: 'php-curl/lib/php-curl.js',
    find: "CURLOPT_CUSTOMREQUEST => '${request.method}',\\n`;",
    replace: "CURLOPT_CUSTOMREQUEST => '${request.method}',\\n`;\n" +
      "    if (request.method === 'HEAD') snippet += `${indentation}CURLOPT_NOBODY => true,\\n`;",
    why: 'the snippet waited forever for the body that the answer to HEAD does not have'
  },
  {
    file: 'php-curl/lib/php-curl.js',
    find: "'header', true)}: ` +",
    replace: "'header', true)}${header.value ? ': ' : ';'}` +",
    why: 'curl leaves out "name:" and sends "name;" as an empty header'
  },
  {
    file: 'php-curl/lib/util/parseBody.js',
    find: `new CURLFILE('\${sanitize(value.src, request.body.mode, trimRequestBody)}')`,
    replace: `new CURLFILE('\${sanitize(value.src, request.body.mode, trimRequestBody)}', ` +
      `\${value.contentType ? \`'\${sanitize(value.contentType, request.body.mode)}'\` : 'null'}, ` +
      `'\${sanitize(value.src.split('/').pop(), request.body.mode)}')`,
    why: 'the server got the whole path on this computer as the name, and not the content type'
  },
  {
    file: 'php-curl/lib/php-curl.js',
    find: 'CURLOPT_TIMEOUT => ${options.requestTimeout},',
    replace: "CURLOPT_TIMEOUT${options.requestTimeout ? '_MS' : ''} => ${options.requestTimeout},",
    why: 'the option is in milliseconds, CURLOPT_TIMEOUT in seconds'
  },
  exactBody('php-guzzle/lib/util/parseBody.js'),
  {
    file: 'php-guzzle/lib/phpGuzzle.js',
    find: 'value: connectionTimeout });',
    replace: 'value: connectionTimeout / 1000 });',
    why: 'the option is in milliseconds, Guzzle wants seconds'
  },
  {
    file: 'php-guzzle/lib/phpGuzzle.js',
    find: `      return header;
    }, {});`,
    replace: `      return header;
    }, Object.create(null));`,
    why: 'a header named "constructor"'
  },
  {
    file: 'php-guzzle/lib/util/parseBody.js',
    find: "'${JSON.stringify(jsonBody, null, indentation.length)}';",
    replace: "'${sanitizeString(JSON.stringify(jsonBody, null, indentation.length))}';",
    why: 'not escaped'
  },
  {
    file: 'php-guzzle/lib/util/parseBody.js',
    find: "tryFopen('${data.src}', 'r')",
    replace: "tryFopen('${sanitizeString(data.src)}', 'r')",
    why: 'not escaped'
  },

  // C#, where three more characters end a line
  ...['csharp-httpclient/lib/util.js', 'csharp-restsharp/lib/util.js'].map((file) => ({
    file,
    find: "inputString.replace(/\\\\/g, '\\\\\\\\').replace(/\"/g, '\\\\\"')",
    replace: "inputString.replace(/\\\\/g, '\\\\\\\\').replace(/\"/g, '\\\\\"')" +
      ".replace(/\\n/g, '\\\\n').replace(/\\r/g, '\\\\r')" +
      ".replace(/\\u0085/g, '\\\\u0085').replace(/\\u2028/g, '\\\\u2028').replace(/\\u2029/g, '\\\\u2029')",
    why: 'line breaks inside a string literal'
  })),
  {
    file: 'csharp-httpclient/lib/httpclient.js',
    find: 'TimeSpan.FromSeconds(',
    replace: 'TimeSpan.FromMilliseconds(',
    why: 'the option is in milliseconds'
  },
  {
    file: 'csharp-httpclient/lib/parseRequest.js',
    find: 'new StringContent(${JSON.stringify(requestBody[requestBody.mode])}, null, ',
    replace: 'new StringContent(${JSON.stringify(requestBody[requestBody.mode])' +
      ".replace(/\\u0085/g, '\\\\u0085').replace(/\\u2028/g, '\\\\u2028').replace(/\\u2029/g, '\\\\u2029')}, null, ",
    why: 'line breaks inside a string literal'
  },
  {
    file: 'csharp-httpclient/lib/parseRequest.js',
    find: '"${parseContentType(contentType)}"',
    replace: '"${sanitize(parseContentType(contentType))}"',
    why: 'not escaped'
  },
  {
    file: 'csharp-httpclient/lib/parseRequest.js',
    find: '`${contentType}");`',
    replace: '`${sanitize(contentType)}");`',
    why: 'not escaped'
  },
  {
    file: 'csharp-restsharp/lib/restsharp.js',
    find: 'UserAgent = "${userAgentHeader.value}"',
    replace: 'UserAgent = "${sanitize(userAgentHeader.value)}"',
    why: 'not escaped'
  },
  {
    file: 'csharp-restsharp/lib/parseRequest.js',
    find: 'request.AddParameter("${contentType}"',
    replace: 'request.AddParameter("${sanitize(contentType)}"',
    why: 'not escaped'
  },
  {
    file: 'csharp-restsharp/lib/parseRequest.js',
    find: 'request.AddParameter("${parseContentType(request)}"',
    replace: 'request.AddParameter("${sanitize(parseContentType(request))}"',
    why: 'not escaped'
  }
];
