// Runs proxy auto-configuration files. The functions below are the ones that such files expect,
// written after their description on MDN ("Proxy Auto-Configuration (PAC) file").
//
// Names are not looked up here: this process has no network. `find` ends with the name that is
// missing, the application looks it up, and asks again with the answer.
(() => {
  'use strict';
  const global = globalThis;
  const evaluate = global.eval;
  const DAYS = ['SUN', 'MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT'];
  const MONTHS = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];

  let known = Object.create(null);
  let own = '127.0.0.1';
  let missing = null;

  /** The four numbers of an IPv4 address as one, or null. */
  const toNumber = (text) => {
    const parts = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(String(text));
    if (!parts || parts.slice(1).some((part) => part > 255)) return null;
    return parts.slice(1).reduce((all, part) => all * 256 + Number(part), 0);
  };

  const dnsResolve = (host) => {
    const name = String(host).toLowerCase();
    if (toNumber(name) !== null) return name;
    if (name in known) return known[name];
    // A script can catch this, but its answer does not count any more.
    missing ??= name;
    throw new Error(`"${name}" is not looked up yet`);
  };

  const isInNet = (host, pattern, mask) => {
    const [address, network, bits] = [dnsResolve(host), pattern, mask].map(toNumber);
    if (address === null || network === null || bits === null) return false;
    return ((address & bits) >>> 0) === ((network & bits) >>> 0);
  };

  const shExpMatch = (text, expression) => {
    const signs = { '.': '\\.', '*': '.*', '?': '.' };
    const pattern = String(expression).replace(/[.*?]/g, (sign) => signs[sign]);
    return new RegExp(`^(?:${pattern})$`).test(String(text));
  };

  /** Takes a last argument "GMT" away and gives a reader of the time in that zone. */
  const clock = (args) => {
    const now = new Date();
    const isUtc = String(args.at(-1)).toUpperCase() === 'GMT';
    const zone = isUtc ? 'getUTC' : 'get';
    return [isUtc ? args.slice(0, -1) : args, (part) => now[zone + part]()];
  };

  /** The end can lie before the start: from Friday to Monday, from 22 to 6. */
  const isBetween = (value, from, to) =>
    from <= to ? from <= value && value <= to : value >= from || value <= to;

  const weekdayRange = (...all) => {
    const [args, read] = clock(all);
    const days = args.map((day) => DAYS.indexOf(String(day).toUpperCase()));
    if (!days.length || days.includes(-1)) return false;
    return isBetween(read('Day'), days[0], days.at(-1));
  };

  const timeRange = (...all) => {
    const [args, read] = clock(all);
    const n = args.map(Number);
    if (n.some(Number.isNaN)) return false;
    const now = read('Hours') * 3600 + read('Minutes') * 60 + read('Seconds');
    const at = (hours, minutes = 0, seconds = 0) => hours * 3600 + minutes * 60 + seconds;
    switch (n.length) {
      case 1: return read('Hours') === n[0];
      // The last hour or minute belongs to the range as a whole, as in browsers.
      case 2: return isBetween(now, at(n[0]), at(n[1], 59, 59));
      case 4: return isBetween(now, at(n[0], n[1]), at(n[2], n[3], 59));
      case 6: return isBetween(now, at(n[0], n[1], n[2]), at(n[3], n[4], n[5]));
      default: return false;
    }
  };

  const dateRange = (...all) => {
    const [args, read] = clock(all);
    // A number up to 31 is a day, a larger one a year, and a word is a month.
    const parts = args.map((value) => {
      const month = MONTHS.indexOf(String(value).toUpperCase());
      if (month >= 0) return ['month', month];
      const number = Number(value);
      if (!Number.isInteger(number) || number < 1) return ['?', 0];
      return number <= 31 ? ['day', number] : ['year', number];
    });
    const today = { year: read('FullYear'), month: read('Month'), day: read('Date') };
    const half = parts.length === 1 ? 1 : parts.length / 2;
    const [start, end] = [parts.slice(0, half), parts.slice(-half)];
    const kinds = (side) => side.map(([kind]) => kind).join();
    if (!parts.length || kinds(start) !== kinds(end) || kinds(start).includes('?')) return false;
    if (new Set(start.map(([kind]) => kind)).size !== start.length) return false;
    const value = (side) => {
      const of = Object.fromEntries(side);
      return (of.year ?? 0) * 512 + (of.month ?? 0) * 32 + (of.day ?? 0);
    };
    const now = value(start.map(([kind]) => [kind, today[kind]]));
    const [from, to] = [value(start), value(end)];
    // Years do not start again.
    if (kinds(start).includes('year')) return from <= now && now <= to;
    return isBetween(now, from, to);
  };

  const isPlainHostName = (host) => !/[.:]/.test(String(host));
  const functions = {
    isPlainHostName,
    dnsDomainIs: (host, domain) => String(host).endsWith(String(domain)),
    localHostOrDomainIs: (host, full) => String(host) === String(full)
      || (isPlainHostName(host) && String(full).startsWith(`${host}.`)),
    isResolvable: (host) => dnsResolve(host) !== null,
    isInNet,
    dnsResolve,
    convert_addr: (address) => (toNumber(address) ?? 0) | 0,
    myIpAddress: () => own,
    dnsDomainLevels: (host) => String(host).split('.').length - 1,
    shExpMatch,
    weekdayRange,
    dateRange,
    timeRange,
    alert: () => {},
  };
  for (const [name, value] of Object.entries(functions)) {
    Object.defineProperty(global, name, { value, writable: true, configurable: true });
  }

  const tools = {
    /** Runs the file once, which gives us its function. */
    load: (text) => {
      evaluate(text);
      if (typeof global.FindProxyForURL !== 'function') {
        throw new Error('the function FindProxyForURL is missing');
      }
      return true;
    },
    /** `{ needs }` with a name to look up, or `{ answer }`. `names` holds addresses or null. */
    find: ({ url, host, names, address }) => {
      known = Object.assign(Object.create(null), names);
      own = address;
      missing = null;
      let answer;
      try {
        answer = global.FindProxyForURL(url, host);
      } catch (error) {
        if (missing === null) throw error;
      }
      if (missing !== null) return { needs: missing };
      if (typeof answer !== 'string') throw new Error('FindProxyForURL did not return a text');
      return { answer };
    },
  };
  Object.defineProperty(global, 'codegen', { value: tools });
})();
