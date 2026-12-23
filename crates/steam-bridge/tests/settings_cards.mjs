import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const source = readFileSync(new URL('../js/settings_cards.js', import.meta.url), 'utf8');
const plain = (v) => JSON.parse(JSON.stringify(v));
const answer = (body, good = true) => ({ BSuccess: () => good, GetEResult: () => (good ? 1 : 2), Body: () => ({ toObject: () => body, mono_downmix: () => body.mono, enabled: () => body.on }) });
const compat = { tools: [{ name: 'proton_9', display_name: 'Proton 9' }, { name: 'proton_4', display_name: 'Proton 4', is_legacy: true }],
  aliases: [{ alias: 'exp', display_name: 'Proton Experimental' }], default_tool_identifier: 'exp' };
const audio = { mono: true, on: false };
const calls = [];
const modules = {
  'CompatManager.GetCompatTools#1': { GetCompatTools: async (r) => { assert.ok(!r.appid); return answer(compat); }, SpecifyCompatTool: async (r) => { calls.push(plain(r)); compat.selected_tool_identifier = r.tool_name; return answer({}); } },
  'Gamescope.GetState#1': { GetState: async () => answer({ state: { is_look_supported: true, look_names: ['grayscale'] } }) },
  'Audio.GetSupportedFeatures#1': { GetSupportedFeatures: async () => answer(audio), GetMonoDownmixEnabled: async () => answer(audio), SetMonoDownmixEnabled: async (r) => { audio.on = r.enabled; return answer({}); } },
};
const keyboard = { HapticPreset: 2, TrackPadTypingInputScale: 1, TrackpadTypingTriggerAsClick: true, layouts: [0, 7], SetHapticSettings(v) { this.HapticPreset = v; },
  GetKeyboardLayoutSettings() { return { selectedLayouts: this.layouts }; }, SetValidKeyboardLayouts(v) { this.layouts = v; } };
modules.KeyboardSettings = keyboard;
const settings = { bRemotePlayEnabled: false, eRemotePlayP2PScope: 0, unused: 'x' };
const window = { __dsW: (n) => modules[n], RemotePlayStore_SteamUI: { settings, devices: [{ clientName: 'PC', status: 'Connected', secret: 1 }] } };
const RemotePlay = { SetRemotePlayEnabled: (v) => setTimeout(() => { settings.bRemotePlayEnabled = v; }, 5), SetStreamingP2PScope: (v) => { settings.eRemotePlayP2PScope = v; } };
const x = { vecValidDownloadRegions: [{ nRegionID: 5, strRegionName: 'Warsaw' }, { nRegionID: 6, strRegionName: 'Berlin' }], nSelectedBetaID: -1,
  vecAvailableClientBetas: [{ nBetaID: 3, strName: 'Steam Deck Beta' }, { nBetaID: 9, strName: 'Private' }] };
const clientSettings = { download_region: 5 };
window.settingsStore = { settings: x, clientSettings };
let language = 'english', branch = 1;
const Settings = { GetAvailableLanguages: async () => [{ strShortName: 'english' }, { strShortName: 'russian' }], GetCurrentLanguage: async () => language, SetCurrentLanguage: (v) => { language = v; },
  SetSetting: (v) => { Object.assign(clientSettings, v); }, SelectClientBeta: (v) => { x.nSelectedBetaID = v; } };
const Updates = { GetOSBranchList: async () => [{ eBranch: 1 }, { eBranch: 3 }], GetCurrentOSBranch: async () => ({ eBranch: branch }), SelectOSBranch: async (v) => { branch = v; } };
modules.CMsgClientSettings = { fromObject: (v) => ({ serializeBase64String: () => v }) };
modules.CMsgSelectOSBranchParams = class { set_branch(v) { this.v = v; } serializeBase64String() { return this.v; } };
const run = async (page, c = null) => plain(await runInNewContext(source.replace('__PAGE__', JSON.stringify(page)).replace('__COMMAND__', JSON.stringify(c)),
  { window, SteamClient: { RemotePlay, Settings, Updates }, Error, Promise, setTimeout: (f) => setTimeout(f, 2) }));

let v = await run('compatibility');
assert.deepEqual([v.tools.map((t) => t.id), v.tools[2].hidden, v.selected, v.standard], [['exp', 'proton_9', 'proton_4'], true, '', 'Proton Experimental']);
v = await run('compatibility', { key: 'tool', value: 'proton_9' });
assert.equal(v.selected, 'proton_9');
assert.deepEqual(calls, [{ tool_name: 'proton_9' }]);
assert.deepEqual(await run('remoteplay'), { enabled: false, locked: false, scope: 0, devices: [{ name: 'PC', status: 'Connected' }] });
assert.equal((await run('remoteplay', { key: 'enabled', value: true })).enabled, true, 'waits for the store');
assert.equal((await run('remoteplay', { key: 'p2p', value: 4 })).scope, 4);
assert.deepEqual(await run('accessibility'), { looks: ['grayscale'], mono: false });
assert.equal((await run('accessibility', { key: 'mono', value: true })).mono, true);
audio.mono = false;
assert.equal((await run('accessibility')).mono, null, 'not offered by this sound server');
assert.deepEqual(await run('keyboard'), { haptic: 2, scale: 1, trigger: true, layouts: [0, 7] });
for (const [key, value] of [['haptic', 0], ['scale', 1.5], ['trigger', false], ['layouts', [0, 7, 18]]]) assert.deepEqual((await run('keyboard', { key, value }))[key], value);
v = await run('selectors');
assert.deepEqual([v.language.now, v.region.now, v.channel.now, v.channel.list], ['english', 5, 'stable', [{ id: 'stable' }, { id: 'beta' }]], 'only branches this device has');
for (const [key, value] of [['language', 'russian'], ['region', 6], ['channel', 'beta'], ['channel', 'stable']]) assert.equal((await run('selectors', { key, value }))[key].now, value);
x.nSelectedBetaID = 9;
assert.equal((await run('selectors')).channel.now, null, 'an unknown client beta is no channel');
Updates.GetOSBranchList = async () => [];
assert.equal((await run('selectors')).channel, null, 'not SteamOS');
window.RemotePlayStore_SteamUI = undefined;
assert.equal(await run('remoteplay'), null);
console.log('settings cards: ok');
