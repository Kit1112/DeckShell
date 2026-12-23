// Settings -> Notifications: the snapshot of Steam's preferences and the write through its own toggle method.
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8');
const store = () => ({
  notificationPreferences: [{ notification_type: 6, notification_targets: 1 | 8 }, { notification_type: 5, notification_targets: 1 }],
  calls: [],
  // sp.js SettingsStore.ToggleNotificationPreference
  ToggleNotificationPreference(type, bit) {
    this.calls.push([type, bit]);
    for (const p of this.notificationPreferences) if (p.notification_type === type) { p.notification_targets ^= bit; if (p.notification_targets) p.notification_targets |= 1; }
  },
});
const snapshot = async (settingsStore) => (await runInNewContext(read('../src/screens/settings_snapshot.js'),
  { window: { settingsStore }, settingsStore, SteamClient: {}, setTimeout, Uint8Array, ArrayBuffer, DataView })).n;
const S = store();
assert.deepEqual({ ...await snapshot(S) }, { '6.1': true, '6.2': false, '6.8': true, '5.1': true, '5.2': false, '5.8': false });
assert.deepEqual({ ...await snapshot({}) }, {}, 'unknown preferences stay unknown');

const template = read('../src/setters.rs').match(/fn notification_target_js[\s\S]*?format!\("([\s\S]*?)"\)/)[1].replace(/\\\n\s*/g, '');
const js = (kind, bit, on) => template.replaceAll('{kind}', kind).replaceAll('{bit}', bit).replaceAll('{on}', on).replaceAll('{{', '{').replaceAll('}}', '}');
const set = (...a) => runInNewContext(js(...a), { settingsStore: S });
set(5, 8, true); set(5, 8, true);
assert.equal(S.notificationPreferences[1].notification_targets, 9);
assert.deepEqual(S.calls, [[5, 8]], 'a repeated write must not toggle back');
set(6, 8, false);
assert.equal(S.notificationPreferences[0].notification_targets, 1);
assert.throws(() => set(99, 8, true), /no preference/);
console.log('notification targets: ok');
