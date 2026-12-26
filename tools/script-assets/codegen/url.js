// What the generators take from Node's `url`: the global URL class, and `parse`, which the
// RestSharp generator uses to ask one question about a text that `new URL` refuses: does it have
// a host name? `reference.mjs` compares the answer with Node's own `url.parse`.
const HOSTLESS = /^javascript:?$/i;
const SLASHED = /^(?:https?|ftp|gopher|file|wss?):$/;
const HAS_AUTHORITY = /^\/\/[^@/]+@[^@/]+/;
const NOT_IN_HOST = /[\0\t\n\r #%/:<>?@[\\\]^|]/;
const NOT_IN_IPV6 = /[\0\t\n\r #%/<>?@\\^|]/;

function parse (text) {
  let rest = text.replace(/^[\0-\x20\xa0\ufeff]+|[\0-\x20\xa0\ufeff]+$/g, '');
  const split = rest.search(/[?#]/);
  const head = split < 0 ? rest : rest.slice(0, split);
  rest = head.replace(/\\/g, '/') + rest.slice(head.length);
  // A plain path.
  if (!/[#@]/.test(rest) && /^\/\/?(?!\/)[^?\s]*(\?\S*)?$/.test(rest)) return { hostname: null };

  const protocol = /^[a-z0-9.+-]+:/i.exec(rest)?.[0];
  const hostless = protocol !== undefined && HOSTLESS.test(protocol);
  if (protocol) rest = rest.slice(protocol.length);
  const slashes = (protocol || HAS_AUTHORITY.test(rest)) && rest.startsWith('//');
  if (slashes && !hostless) rest = rest.slice(2);
  if (hostless || !(slashes || (protocol && !SLASHED.test(protocol)))) return { hostname: null };

  rest = rest.replace(/^[^/?#]*/, (authority) => authority.replace(/[\t\n\r]/g, ''));
  const authority = /^[^/?#]*/.exec(rest)[0];
  const at = authority.lastIndexOf('@');
  if (at >= 0) decodeURIComponent(authority.slice(0, at));
  const host = /^[^ "%';<>\\^`{|}]*/.exec(authority.slice(at + 1))[0].replace(/:[0-9]*$/, '');
  const ipv6 = host.startsWith('[') && host.endsWith(']');
  const hostname = ipv6 ? host : host.split(':')[0];
  if (hostname.length <= 255 && (ipv6 ? NOT_IN_IPV6 : NOT_IN_HOST).test(hostname)) {
    throw new TypeError('Invalid URL');
  }
  // A name that is not ASCII has to survive the conversion to Punycode.
  if (!ipv6 && /[^\0-\x7f]/.test(hostname)) new URL(`http://${hostname}`);
  return { hostname };
}

module.exports = { URL: globalThis.URL, URLSearchParams: globalThis.URLSearchParams, parse };
