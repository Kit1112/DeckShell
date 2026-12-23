import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import assert from 'node:assert/strict';
const js = readFileSync(new URL('../src/screens/recording_capability.js', import.meta.url), 'utf8');
async function probe({value=true, result=1, missing=false}={}) {
  const calls=[];
  const service = {async GetPlatformCapabilities(request) {
    calls.push(request);
    return {GetEResult:()=>result, Body:()=>({per_process_audio_capture:()=>value})};
  }};
  const window = {__dsW: name => { if (missing || name !== 'GameRecording') throw Error('not found'); return service; }};
  return {value:await runInNewContext(js, {window, Symbol}),calls};
}
assert.equal((await probe()).value, true);
assert.equal((await probe({value:false})).value, false);
assert.equal((await probe({value:'true'})).value, null);
assert.equal((await probe({result:2})).value, null);
assert.equal((await probe({missing:true})).value, null);
console.log('recording capability: 5 cases passed');
