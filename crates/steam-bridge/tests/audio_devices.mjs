import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const source = readFileSync(new URL('../js/audio_devices.js', import.meta.url), 'utf8');
const plain = (v) => JSON.parse(JSON.stringify(v));
function steam({ delay = 0 } = {}) {
  const calls = [], queue = [];
  const s = { activeOutputDeviceId: 5, activeInputDeviceId: 5, overrideOutputDeviceId: -1, overrideInputDeviceId: -1, vecDevices: [
    { id: 5, sName: 'Codec', bHasOutput: true, bHasInput: true },
    { id: 9, sName: 'Headset', bHasOutput: true, bHasInput: false }] };
  let wait = delay;
  const later = (f) => { wait = delay; queue.push(f); };
  const Audio = {
    GetDevices: async () => { if (queue.length && wait-- <= 0) queue.shift()(); return plain(s); },
    SetDefaultDeviceOverride: (id, dir) => { calls.push(['set', id, dir]); later(() => { s[dir ? 'overrideOutputDeviceId' : 'overrideInputDeviceId'] = id; s[dir ? 'activeOutputDeviceId' : 'activeInputDeviceId'] = id; }); },
    ClearDefaultDeviceOverride: (dir) => { calls.push(['clear', dir]); later(() => { s[dir ? 'overrideOutputDeviceId' : 'overrideInputDeviceId'] = -1; }); },
  };
  const run = async (c) => plain(await runInNewContext(source.replace('__COMMAND__', JSON.stringify(c)), { SteamClient: { System: { Audio } }, Promise, setTimeout: (f) => setTimeout(f, 0) }));
  return { calls, run };
}
const s = steam({ delay: 2 });
let v = await s.run(null);
assert.deepEqual(v[1].devices.map((d) => [d.id, d.name]), [[5, 'Codec'], [9, 'Headset']]);
assert.deepEqual(v[0].devices.map((d) => d.id), [5], 'a headphone output is not a microphone');
v = await s.run({ dir: 1, id: 9 });
assert.deepEqual([v[1].override, v[1].active, v[0].override], [9, 9, -1]);
v = await s.run({ dir: 1, id: -1 });
assert.equal(v[1].override, -1);
assert.deepEqual(s.calls, [['set', 9, 1], ['clear', 1]]);
console.log('audio devices: ok');
