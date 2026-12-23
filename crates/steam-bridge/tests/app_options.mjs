// node crates/steam-bridge/tests/app_options.mjs
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';

const source = readFileSync(new URL('../js/app_options.js', import.meta.url), 'utf8');
const plain = (v) => JSON.parse(JSON.stringify(v));
function steam({ ok = true, settings = [], eresult = 1 } = {}) {
    const calls = [];
    const store = { m_setPrivateApps: new Set([7]), UpdatePrivateApps(v) { this.m_setPrivateApps = v; } };
    const answer = (settingsBody) => ({ GetEResult: () => eresult, Body: () => ({ toObject: () => settingsBody }) });
    const modules = {
        Request: { Init: (type) => { const body = { type }; return { body, Body: () => ({ set_appids: (v) => { body.appids = v; }, set_private: (v) => { body.private = v; } }) }; } },
        CAccountPrivateApps_ToggleAppPrivacy_Request: 'toggle-request',
        'AccountPrivateApps.ToggleAppPrivacy#1': { ToggleAppPrivacy: async (transport, r) => { calls.push([transport, plain(r.body)]); return { BSuccess: () => ok, GetErrorMessage: () => 'denied' }; } },
        GameRecording: {
            GetPerGameSettings: async () => answer({ settings }),
            SetPerGameSettings: async (v) => { calls.push(['set', plain(v)]); return answer({}); },
            DeletePerGameSettings: async (v) => { calls.push(['delete', plain(v)]); return answer({}); },
        },
    };
    const window = {
        __dsW: (n) => { if (!(n in modules)) throw new Error('missing ' + n); return modules[n]; },
        cm: { GetServiceTransport: () => 'transport' }, appStore: store,
        appDetailsStore: { GetAppDetails: () => ({ vecDLC: [{ unAppID: 43 }, { unAppID: 44 }] }) },
    };
    return { calls, store, run: (command) => runInNewContext(source.replace('__COMMAND__', JSON.stringify(command)), { window, Set, Error }) };
}

let s = steam();
assert.equal(await s.run({ kind: 'private', id: 42, dlc: true, on: true }), true);
assert.deepEqual(s.calls, [['transport', { type: 'toggle-request', appids: [42, 43, 44], private: true }]]);
assert.deepEqual([...s.store.m_setPrivateApps], [7, 42, 43, 44]);
s = steam();
await s.run({ kind: 'private', id: 7, dlc: false, on: false });
assert.deepEqual(s.calls[0][1].appids, [7]);
assert.deepEqual([...s.store.m_setPrivateApps], []);
s = steam({ ok: false });
await assert.rejects(s.run({ kind: 'private', id: 42, dlc: false, on: true }), /denied/);
assert.deepEqual([...s.store.m_setPrivateApps], [7], 'a refused change is not shown as made');

const id = '12884901888033554432';
assert.equal(await steam().run({ kind: 'recording', gameid: id }), true, 'no entry = recorded');
assert.equal(await steam({ settings: [{ gameid: id, enabled: false }] }).run({ kind: 'recording', gameid: id }), false);
assert.equal(await steam({ settings: [{ gameid: id, enabled: true, minutes: 30 }] }).run({ kind: 'recording', gameid: id }), true);
assert.equal(await steam({ eresult: 2 }).run({ kind: 'recording', gameid: id }), null);
s = steam();
await s.run({ kind: 'set-recording', gameid: id, on: false });
await s.run({ kind: 'set-recording', gameid: id, on: true });
assert.deepEqual(s.calls, [['set', { game_settings: { gameid: id, enabled: false } }], ['delete', { gameid: id }]]);
await assert.rejects(steam({ eresult: 8 }).run({ kind: 'set-recording', gameid: id, on: false }), /result 8/);
console.log('app options: ok');
