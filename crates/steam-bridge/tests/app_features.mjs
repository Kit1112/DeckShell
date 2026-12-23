// js::APPS, column 18: the bit mask follows model::APP_FEATURES and never breaks the app list.
import fs from 'node:fs';
import vm from 'node:vm';
import assert from 'node:assert/strict';
const read = (p) => fs.readFileSync(new URL(p, import.meta.url), 'utf8');
const script = read('../src/js.rs').match(/pub const APPS: &str = r#"([\s\S]*?)"#;/)[1];
const names = [...read('../src/model.rs').match(/APP_FEATURES: \[&str; 19\] = \[([\s\S]*?)\]/)[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
const app = (appid, categories, tags, extra = {}) => ({ appid, display_name: `App ${appid}`, BIsShortcut: () => false, GetGameID: () => appid,
  BHasStoreCategory: (n) => categories.includes(n), BHasStoreTag: (n) => tags.includes(n), ...extra });
const apps = [app(1, [2, 38, 22], [122]), app(2, [], [], { xbox_controller_support: 1 }), app(3, [28], [9]),
  app(4, [], [], { BHasStoreCategory: undefined })];
const rows = vm.runInNewContext(script, { collectionStore: { GetCollection: () => ({ allApps: [] }), allAppsCollection: { allApps: apps } } });
const features = (row) => names.filter((_, i) => (row[18] >> i) & 1);
assert.equal(names.length, 19);
assert.deepEqual(features(rows[0]), ['SinglePlayer', 'CoOp', 'Achievements', 'GenreRPG']);
assert.deepEqual(features(rows[1]), ['PartialControllerSupport']);
assert.deepEqual(features(rows[2]), ['FullControllerSupport', 'PartialControllerSupport', 'GenreStrategy']);
assert.equal(rows[3][18], 0, 'an app without the methods stays in the list');
console.log('app features: ok');
