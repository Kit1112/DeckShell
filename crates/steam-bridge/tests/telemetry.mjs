import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const source = readFileSync(new URL('../js/telemetry.js', import.meta.url), 'utf8');
const plain = (v) => JSON.parse(JSON.stringify(v));
function steam(state, { delay = 0, applies = true } = {}) {
  const calls = [];
  let pending = 0;
  const later = (f) => { if (applies) { pending = delay; queue.push(f); } };
  const queue = [];
  const ok = { BSuccess: () => true, GetEResult: () => 1 };
  const service = {
    GetState: async () => { if (queue.length && pending-- <= 0) queue.shift()(); return { ...ok, Body: () => ({ toObject: () => ({ state }) }) }; },
    SetEnabled: async (v) => { calls.push(plain(v)); later(() => { state.is_enabled = v.enabled; }); return ok; },
    SetPluginEnabled: async (v) => { calls.push(plain(v)); later(() => { state.plugins.find((p) => p.etype === v.etype).is_enabled = v.enabled; }); return ok; },
  };
  const window = { __dsW: (n) => { assert.equal(n, 'SteamOSSLS.GetState#1'); return service; } };
  return { calls, run: (c) => runInNewContext(source.replace('__COMMAND__', JSON.stringify(c)), { window, Error, Number, Promise, setTimeout: (f) => setTimeout(f, 0) }) };
}
const state = () => ({ is_available: true, is_enabled: false, plugins: [{ etype: 1, is_available: true, is_enabled: true }, { etype: 2, is_available: false, is_enabled: true }] });
let s = steam(state(), { delay: 3 });
assert.deepEqual(plain(await s.run(null)), { enabled: false, 1: null }, 'parts are unknown while the collection is off');
assert.deepEqual(plain(await s.run({ key: 'enabled', on: true })), { enabled: true, 1: true }, 'waits until the service has applied it');
assert.deepEqual(plain(await s.run({ key: '1', on: false })), { enabled: true, 1: false });
assert.deepEqual(s.calls, [{ enabled: true }, { etype: 1, enabled: false }]);
assert.equal(await steam({ is_available: false }).run(null), null);
await assert.rejects(steam(state(), { applies: false }).run({ key: 'enabled', on: true }), /not applied/);
console.log('telemetry: ok');
