const reasons = [
  ['prompt prompt-continued', 'The package takes "curl" after the prompt for the URL.'],
  ['comment-before', 'The package cannot read a comment before the command.'],
  ['lost-backslashes', 'The package stops at the comment between the lines.'],
  ['ansi-c', 'The package does not decode octal escapes.'],
  ['variables', 'The package drops the braces of ${TOKEN}.'],
  ['substitution', 'The package ends $(...) at the first double quote.'],
  ['heredoc heredoc-binary here-string stdin-file urlencode-stdin form-stdin upload-stdin', 'The package takes the redirection for a part of the URL.'],
  ['heredoc-tabs json json-pieces json-own-type json-file', 'The package does not know --json.'],
  ['stdin-unknown data-file-and-text urlencode-file', 'The package takes the file name for a form field.'],
  ['cmd-old-style cmd-escapes', 'The package fails on this cmd text.'],
  ['joined-with-value', 'The package does not read a value that is joined to a short option.'],
  ['url-option', 'curl fetches all URLs and the first one is the request here. The package takes the last one.'],
  ['next', 'The package mixes the options of both requests.'],
  ['proxy-and-certificates', 'The package does not know -x and takes its value for the URL.'],
  ['get-with-form', 'curl sends a form with POST, also with -G.'],
  ['get-data-head get-data-method get-query-no-path url-query-and-get postman-25 postman-32', 'With -G the data goes only to the query. The package sends it in the body too.'],
  ['get-with-upload upload-named upload-query', 'The package loses the file of -T.'],
  ['upload upload-host postman-20', 'curl adds the file name to a URL that ends with / or has no path. The package does not, and it loses the file.'],
  ['data-empty', "curl sends POST for -d ''."],
  ['data-not-a-form data-plain-text data-encoded-braces data-file data-raw-at urlencode-content urlencode-equals-content urlencode-bad-name urlencode-two-in-name postman-11 postman-13 postman-43 postman-48 postman-53 postman-54 postman-55 postman-59 postman-61 postman-87 postman-103 postman-104',
    'curl gives this body the Content-Type of a form. The package leaves that out, so another type would be sent.'],
  ['data-bad-percent data-bad-utf8', 'The package fails on a % that is no escape.'],
  ['data-form-type-charset postman-85', 'The package keeps the text because of the charset. Both send the same fields.'],
  ['data-no-type headers-removed', "-H 'Name:' removes a header. The package sends it empty."],
  ['data-binary-file', 'The package takes the file name for the text of the body.'],
  ['urlencode-forms', 'curl keeps the order of the data options. The package puts --data-urlencode last.'],
  ['get-query', 'The package puts the query after the fragment.'],
  ['get-query-open', 'curl adds no second & to the query.'],
  ['url-query', 'The package does not know --url-query.'],
  ['form-text', 'The package does not know --form-string.'],
  ['form-types form-files', 'The package does not read ;filename= and the charset in ;type=.'],
  ['form-file-list', 'curl sends two files. The package reads one name with a comma in it.'],
  ['form-text-from-file', 'The package takes "<x.txt" for the text.'],
  ['form-other-type', 'The package drops the Content-Type header.'],
  ['form-extras', 'The package takes ;headers= and ;encoder= for a part of the text.'],
  ['browser-multipart postman-89', 'The package loses the type of the file.'],
  ['browser-multipart-odd', 'A row cannot hold the extra header of the part, so the body stays text. The package drops the header.'],
  ['postman-63', 'The part has text in it. The package takes its file name for a path on this computer.'],
  ['postman-64', 'curl ends a quoted value at the next quote and warns. The package takes everything.'],
  ['agent-referer', 'The package does not know -e.'],
  ['agent-own-header cookie-own-header', 'A header of -H replaces the one of the option. The package sends both.'],
  ['cookies postman-105', 'curl sends one Cookie header. The package writes two.'],
  ['cookie-file', 'A -b value without = is a file name. The package sends it as a cookie.'],
  ['range range-open', 'The package does not know -r.'],
  ['user', 'A password can have a colon in it. The package cuts it there.'],
  ['user-own-header', 'The Authorization header of -H wins over -u. The package keeps both.'],
  ['digest-in-url', 'The app signs with the user of the auth, so the user of the URL moves there.'],
  ['negotiate', 'The package makes Basic auth of --negotiate.'],
  ['bearer bearer-and-user', 'The package does not know --oauth2-bearer.'],
  ['sigv4 sigv4-short', 'The package does not know --aws-sigv4.'],
  ['url-proto-default', 'The package does not know --proto-default.'],
  ['url-escaped-glob', "A backslash before [ ] { } belongs to curl's URL patterns. The package keeps it."],
  ['url-background url-background-more', 'The package fails on & after the command.'],
  ['expand', 'The package does not know --variable.'],
  ['postman-3', 'curl takes the word after --url, whatever it is.'],
  ['postman-26', 'curl sends both h1 headers.'],
  ['postman-44 postman-45', 'curl sends POST with an empty body.'],
  ['postman-67 postman-68', 'The package makes a GraphQL body of this. The same JSON stays raw here.'],
  ['postman-82 postman-83', 'The package fails on a host without a dot.'],
  ['postman-94 postman-95 postman-97', 'A shell ends the command at | & and ;. The package reads on.'],
];
const all = {};
const set = (ids, value) => { for (const id of ids.split(' ')) all[id] = { ...all[id], ...value }; };
const p = list => list.split(' ').map(n => `postman-${n}`).join(' ');
for (const [ids, differs] of reasons) set(ids, { differs });
set(p('46 47 48 49 57 58 64 66 67 68 86 90'), { settings: { follow_redirects: true } });
// The pasted text needs a shell that is as lenient as we are.
set(p('47 48 49 51 57 63 103 104'), { run: c => c.replace(/\n\s+(?=-|https?:)/g, ' \\\n ') });
set(p('71 73 74 75 81 82 96'), { run: c => c.replace(/(\s)([^\s"']+\?[^\s"']*&[^\s"']*)(?=\s|$)/, "$1'$2'") });
set(p('91 92 93'), { run: c => c.replace(/(https:\S+)/, "'$1'") });
set(p('87 88'), { run: c => c.replace(/ \^\n/g, ' \\\n').replace(/\^\\\^"/g, '\\"').replace(/\^([{}[\]])/g, '$1') });
set(p('3'), { run: 'curl --request GET --url --request', ignored: ['another URL: GET'] });
set(p('99'), { run: c => c.replace(' 5678', ''), ignored: ['another URL: 5678'] });
set(p('59'), { run: c => c.replace('\\u{1064A9}', '\\\\u{1064A9}') });
set(p('0'), { error: 5 }); set(p('2'), { error: 19 }); set(p('6 12'), { error: 4 }); set(p('23'), { error: 27 }); set(p('84'), { error: 220 });
set(p('8'), { error: 5, why: 'curl sends a broken request line.' });
set(p('1 4 7'), { accepts: 'The request can be saved without a URL, like in the package.' });
set(p('43'), { accepts: 'The text after the pipe is not read, so its open quote does not matter.', ignored: ['| another command (not run)'] });
set(p('83'), { accepts: 'The host is checked when sending.', ignored: ['& baz (not run)'] });
set(p('98'), { accepts: 'The URL stays as it is.', ignored: ['URL pattern with [ ] or { } (kept as text)'] });
set(p('102'), { accepts: 'Variables of the app are allowed.' });
set(p('13'), { ignored: ['--show-headers'] });
set(p('26'), { ignored: ['--header without a colon'] });
set(p('46'), { ignored: ['$v1 (shell variable, kept as text)'] });
set(p('64'), { ignored: ['--form ;text after the closing quote'] });
set(p('94'), { ignored: ['| id/team (not run)'] });
set(p('95'), { ignored: ['& id/team (not run)'] });
set(p('97'), { ignored: ['; id/team (not run)'] });
set('unclosed-double', { error: 26 }); set('missing-value', { error: 23 }); set('form-bad', { error: 23 });
set('head-with-data', { error: 26 }); set('form-with-data upload-with-data', { error: 30 }); set('get-data-form', { error: 33 });
set('range-post', { skip: 'For a body curl sends Content-Range, which makes no sense for a normal request.' });
export default all;
