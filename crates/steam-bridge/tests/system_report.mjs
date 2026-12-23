// node crates/steam-bridge/tests/system_report.mjs
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';

const source = readFileSync(new URL('../js/system_report.js', import.meta.url), 'utf8');
const reply = (id) => {
    const n = id.length, size = n < 128 ? [n] : [(n & 0x7f) | 0x80, n >> 7];
    return Uint8Array.from([0x0a, ...size, ...Buffer.from(id)]);
};
async function run({ made, saved = 1, api = true }) {
    const calls = [];
    const Report = {
        GenerateSystemReport: async () => { calls.push('generate'); return made; },
        SaveToDesktop: async (id) => { calls.push(`save ${id}`); return { result: saved }; },
        Submit: async () => { calls.push('submit'); return { result: 1 }; },
    };
    const SteamClient = { System: api ? { Report } : {} };
    const out = await runInNewContext(source, { SteamClient, atob, Uint8Array });
    return [out, calls];
}

assert.deepEqual(await run({ made: { result: 1, reply: reply('abc-123').buffer } }), ['saved', ['generate', 'save abc-123']]);
const long = 'r'.repeat(300);
assert.deepEqual(await run({ made: { result: 1, reply: reply(long).buffer } }), ['saved', ['generate', `save ${long}`]]);
assert.deepEqual(await run({ made: { result: 1, reply: Buffer.from(reply('b64')).toString('base64') } }), ['saved', ['generate', 'save b64']]);
assert.deepEqual(await run({ made: { result: 2 } }), ['failed', ['generate']]);
assert.deepEqual(await run({ made: { result: 1, reply: new ArrayBuffer(0) } }), ['failed', ['generate']]);
assert.deepEqual(await run({ made: { result: 1, reply: reply('cut').slice(0, 3).buffer } }), ['failed', ['generate']]);
assert.deepEqual(await run({ made: { result: 1, reply: reply('x').buffer }, saved: 2 }), ['failed', ['generate', 'save x']]);
assert.deepEqual(await run({ api: false }), ['unavailable', []]);
console.log('system report: ok');
