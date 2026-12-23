import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const source = readFileSync(new URL('../js/mail_settings.js', import.meta.url), 'utf8');
function steam(options, ok = true) {
  const sent = [];
  const reply = (body) => ({ BSuccess: () => ok, GetEResult: () => (ok ? 1 : 2), Body: () => ({ toObject: () => body }) });
  const service = {
    GetOptOutEmailOptions: async (t) => { assert.equal(t, 'transport'); return reply(options); },
    SetOptOutEmailOptions: async (t, r) => { assert.equal(t, 'transport'); sent.push(r.values); return reply({}); },
  };
  const Request = { Init: () => { const values = {}; return { values, Body: () => new Proxy({}, { get: (_, k) => (v) => { values[k.replace('set_opt_out_', '')] = v; } }) }; } };
  const window = { cm: { GetServiceTransport: () => 'transport' }, __dsW: (n) => (n === 'Request' ? Request : n.includes('#1') ? service : n) };
  return { sent, run: (c) => runInNewContext(source.replace('__COMMAND__', JSON.stringify(c)), { window, Error, Object }) };
}
let s = steam({ opt_out_wishlist_sales: true });
let now = await s.run(null);
assert.deepEqual([now.all, now.fixed, now[1], now[2]], [false, true, false, true]);
assert.equal(s.sent.length, 0, 'reading writes nothing');
await s.run({ key: '2', on: false });
assert.equal(Object.keys(s.sent[0]).length, 17);
assert.deepEqual([s.sent[0].all, s.sent[0].seasonal_promo, s.sent[0].wishlist_sales, s.sent[0].roadmap_ship], [false, true, true, false], 'the other subscriptions stay');
s = steam({ opt_out_all: true, opt_out_year_in_review: true });
now = await s.run(null);
assert.deepEqual([now.all, now[1]], [true, null]);
await s.run({ key: 'all', on: false });
assert.deepEqual([s.sent[0].all, s.sent[0].year_in_review, s.sent[0].wishlist_sales], [false, true, false]);
await assert.rejects(s.run({ key: '4', on: true }), /unknown subscription/);
await assert.rejects(steam({}, false).run({ key: '1', on: true }), /GetOptOutEmailOptions/);
console.log('mail_settings: ok');
