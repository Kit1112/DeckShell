import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const source = readFileSync(new URL('../js/upload_screenshot.js', import.meta.url), 'utf8');
function steam(shots, answer = true) {
  const ranges = [], uploads = [];
  const Screenshots = {
    GetAllAppsLocalScreenshotsCount: async () => shots.length,
    GetAllAppsLocalScreenshotsRange: async (a, b) => { ranges.push([a, b]); return shots.slice(a, b + 1); },
    UploadLocalScreenshot: async (...a) => { uploads.push(a); return answer; },
  };
  const run = (file, app, visibility = 2) => runInNewContext(source.replace('__REQUEST__', JSON.stringify({ file, app, visibility })), { SteamClient: { Screenshots } });
  return { ranges, uploads, run };
}
const shot = (app, hHandle, name, more) => ({ strGameID: String(app), hHandle, strUrl: `screenshots/${app}/screenshots/${name}?t=1`, ...more });
const many = Array.from({ length: 1001 }, (_, i) => shot(10, i, `a${i}.jpg`));
let s = steam([...many, shot(20, 7, 'same.jpg'), shot(30, 8, 'same.jpg'), shot(40, 9, 'done.jpg', { bUploaded: true })]);
assert.equal(await s.run('a1000.jpg', 10, 8), 'uploaded');
assert.deepEqual(s.ranges, [[0, 999], [1000, 1003]]);
assert.equal(await s.run('same.jpg', 30), 'uploaded');
assert.equal(await s.run('same.jpg', 99), 'missing', 'an ambiguous name is not guessed');
assert.equal(await s.run('1.jpg', 10), 'missing', 'part of a name is not a match');
assert.equal(await s.run('done.jpg', 40), 'already');
assert.deepEqual(s.uploads, [['10', 1000, 8], ['30', 8, 2]]);
assert.equal(await steam([shot(1, 1, 'x.jpg')], false).run('x.jpg', 1), 'failed');
console.log('upload_screenshot: ok');
