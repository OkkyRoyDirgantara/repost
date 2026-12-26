// Expressions evaluated in Node and in ferrijs-intl. Each must give the same text.
(() => {
  const locales = ['id-ID', 'en-US'];
  const D = 'new Date(1798084923456)'; // 2026-12-24T04:02:03.456Z
  const days = ['new Date(0)', D, 'new Date(Date.UTC(2026, 6, 5, 20, 5, 9))', 'new Date(Date.UTC(2024, 1, 29, 0, 0, 0))'];
  const zones = ['UTC', 'Asia/Jakarta', 'Asia/Makassar', 'Asia/Jayapura', 'America/New_York', 'Europe/London', 'Asia/Kolkata', 'Australia/Lord_Howe'];
  const out = [];
  const q = JSON.stringify;
  const numbers = ['0', '-0', '1', '-1234.5', '1234567.891', '0.000001234', '1e21', 'NaN', 'Infinity', '123456789012345680000', '0.5', '999999', '12345678901234567890n'];
  const numberOptions = [undefined, { style: 'currency', currency: 'IDR' }, { style: 'currency', currency: 'USD' }, { style: 'currency', currency: 'EUR', currencyDisplay: 'name' }, { style: 'currency', currency: 'IDR', minimumFractionDigits: 0, maximumFractionDigits: 0 },
    { style: 'currency', currency: 'JPY', currencyDisplay: 'code' }, { style: 'currency', currency: 'USD', currencySign: 'accounting' }, { style: 'percent' }, { style: 'percent', maximumFractionDigits: 2 }, { minimumFractionDigits: 2, maximumFractionDigits: 2 }, { maximumSignificantDigits: 3 },
    { minimumIntegerDigits: 5, useGrouping: false }, { notation: 'compact' }, { notation: 'compact', compactDisplay: 'long' }, { notation: 'scientific' }, { notation: 'engineering' }, { signDisplay: 'always' }, { style: 'unit', unit: 'kilometer-per-hour' }, { style: 'unit', unit: 'liter', unitDisplay: 'long' }, { roundingMode: 'floor', maximumFractionDigits: 0 }];
  for (const l of locales) for (const o of numberOptions) for (const n of numbers) out.push(['number', `(${n}).toLocaleString(${q(l)}${o ? ', ' + q(o) : ''})`]);
  const dateOptions = [undefined, { dateStyle: 'full' }, { dateStyle: 'long' }, { dateStyle: 'medium' }, { dateStyle: 'short' }, { timeStyle: 'full' }, { timeStyle: 'long' }, { timeStyle: 'medium' }, { timeStyle: 'short' }, { dateStyle: 'full', timeStyle: 'short' }, { dateStyle: 'medium', timeStyle: 'medium' }, { dateStyle: 'short', timeStyle: 'long' },
    { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' }, { year: 'numeric', month: '2-digit', day: '2-digit' }, { month: 'short', day: 'numeric' }, { month: 'long', year: 'numeric' }, { hour: '2-digit', minute: '2-digit' }, { hour: 'numeric', minute: '2-digit', second: '2-digit', hour12: false },
    { hour: 'numeric', minute: '2-digit', hour12: true }, { hourCycle: 'h23', hour: '2-digit', minute: '2-digit', second: '2-digit' }, { weekday: 'short' }, { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' }, { hour: 'numeric', timeZoneName: 'short' }, { hour: 'numeric', timeZoneName: 'long' }, { hour: 'numeric', timeZoneName: 'shortOffset' }, { hour: 'numeric', minute: 'numeric', timeZoneName: 'longGeneric' }, { fractionalSecondDigits: 3, second: 'numeric' }, { era: 'short', year: 'numeric' }, { month: 'numeric' }, { day: 'numeric' }, { dayPeriod: 'long', hour: 'numeric' }];
  for (const l of locales) for (const o of dateOptions) for (const d of days) out.push(['date', `${d}.toLocaleString(${q(l)}, ${q({ ...o, timeZone: 'Asia/Jakarta' })})`]);
  for (const l of locales) for (const z of zones) for (const d of days) {
    out.push(['zone', `${d}.toLocaleString(${q(l)}, ${q({ timeZone: z })})`]);
    out.push(['zone', `${d}.toLocaleString(${q(l)}, ${q({ timeZone: z, dateStyle: 'long', timeStyle: 'long' })})`]);
    out.push(['zone', `${d}.toLocaleTimeString(${q(l)}, ${q({ timeZone: z, timeZoneName: 'longOffset' })})`]);
  }
  for (const l of locales) for (const d of days) {
    out.push(['default', `${d}.toLocaleDateString(${q(l)}, { timeZone: 'UTC' })`], ['default', `${d}.toLocaleTimeString(${q(l)}, { timeZone: 'UTC' })`]);
    out.push(['parts', `JSON.stringify(new Intl.DateTimeFormat(${q(l)}, { timeZone: 'UTC', dateStyle: 'full', timeStyle: 'long' }).formatToParts(${d}))`]);
    out.push(['parts', `JSON.stringify(new Intl.DateTimeFormat(${q(l)}, { timeZone: 'Asia/Jakarta', year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }).formatToParts(${d}))`]);
    out.push(['range', `new Intl.DateTimeFormat(${q(l)}, { timeZone: 'UTC', dateStyle: 'medium' }).formatRange(new Date(0), ${d})`]);
  }
  for (const l of locales) {
    out.push(['parts', `JSON.stringify(new Intl.NumberFormat(${q(l)}, { style: 'currency', currency: 'IDR' }).formatToParts(-1234567.891))`]);
    for (const n of [-10, -1, 0, 1, 2, 5]) for (const unit of ['day', 'month', 'hour', 'year']) for (const numeric of ['auto', 'always']) out.push(['other', `new Intl.RelativeTimeFormat(${q(l)}, { numeric: ${q(numeric)} }).format(${n}, ${q(unit)})`]);
    for (const type of ['conjunction', 'disjunction']) out.push(['other', `new Intl.ListFormat(${q(l)}, { type: ${q(type)} }).format(['a', 'b', 'c'])`]);
    out.push(['other', `['é', 'z', 'a', 'E', 'e', 'Z', '10', '2'].sort((a, b) => a.localeCompare(b, ${q(l)})).join()`], ['other', `['a10', 'a2', 'B1'].sort(new Intl.Collator(${q(l)}, { numeric: true, sensitivity: 'base' }).compare).join()`],
      ['other', `[0, 1, 2, 21].map((n) => new Intl.PluralRules(${q(l)}).select(n) + new Intl.PluralRules(${q(l)}, { type: 'ordinal' }).select(n)).join()`], ['other', `new Intl.DisplayNames(${q(l)}, { type: 'region' }).of('ID')`], ['other', `new Intl.DisplayNames(${q(l)}, { type: 'currency' }).of('IDR')`], ['other', `new Intl.DisplayNames(${q(l)}, { type: 'language' }).of('id')`],
      ['other', `[...new Intl.Segmenter(${q(l)}, { granularity: 'word' }).segment('Halo dunia, apa kabar?')].map((s) => s.segment).join('|')`], ['other', `JSON.stringify(new Intl.DateTimeFormat(${q(l)}, { timeZone: 'UTC' }).resolvedOptions())`], ['other', `JSON.stringify(new Intl.NumberFormat(${q(l)}).resolvedOptions())`]);
  }
  out.push(['error', `new Date(0).toLocaleString('en-US', { timeZone: 'Nope/Zone' })`], ['error', `(1).toLocaleString('en-US', { style: 'currency' })`], ['error', `new Date(NaN).toLocaleString('id-ID')`], ['error', `(1).toLocaleString('xx-invalid-locale-zz')`], ['error', `'I'.toLocaleLowerCase('tr')`]);
  return JSON.stringify(out.map(([kind, code]) => {
    let value;
    try { value = String((0, eval)(code)); } catch (e) { value = `${e.name}: ${e.message}`; }
    return [kind, code, value];
  }));
})()
