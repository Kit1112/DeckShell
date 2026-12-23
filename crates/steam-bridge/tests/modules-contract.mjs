// js/modules.js against both kinds of Steam client: a webpack one and one of ES modules (scopes from the debugger), with
// other minified names, as after any Steam update. Run: node crates/steam-bridge/tests/modules-contract.mjs
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
import assert from 'node:assert/strict';

const text = readFileSync(new URL('../js/modules.js', import.meta.url), 'utf8');
const source = text.slice(text.indexOf('(function')).trim().replace('@VERSION@', '1');
const objects = `
  class a1 { static Get(){ return 'perf'; } SetFPSLimit(){} }
  class a2 { static Get(){ return 'system'; } SetIdleBacklightDimSeconds(){} }
  const zz = { GetState(e){ return t.SendMsg("SteamOSManager.GetState#1", e); } };
  const zy = { GetState(e){ return t.SendMsg("HardwareUpdate.GetState#1", e); }, CheckForUpdates(e){ return t.SendMsg("HardwareUpdate.CheckForUpdates#1", e); } };
  class m1 { getClassName(){ return "CMsgClientSettings"; } }
  function dz(e, r, n){ if (r == 829) return 0; return 8192; }
  const boom = null;`;
const names = {a1: 'SystemPerfStore', a2: 'SystemStore', zz: 'SteamOSManager', zy: 'HardwareUpdate', m1: 'CMsgClientSettings', dz: 'ControllerDeadzone'};
const check = (window, found, kind) => {
  for (const [local, name] of Object.entries(names)) assert.equal(window.__dsW(name), found[local], `${kind}: ${name}`);
  assert.throws(() => window.__dsW('PublishedFile'), /not found: PublishedFile/);
  assert.throws(() => window.__dsW('no such name'), /Unknown Steam module/);
  assert.equal(window.__dsW.version, 1);
};
{ // ES modules: top-level variables of the main chunk
  const c = vm.createContext({window: {}, performance});
  const scope = vm.runInContext(`(()=>{${objects} return {a1,a2,zz,zy,m1,dz,boom, get bad(){ throw Error('TDZ'); }}})()`, c);
  assert.equal(vm.runInContext(source, c)([scope]), 'esm');
  check(c.window, scope, 'esm');
}
{ // webpack: factories by id, exports by minified key
  const c = vm.createContext({window: {}, performance});
  const factories = vm.runInContext(`({7:function(e,x){${objects} Object.assign(x,{a1,a2,zz,zy,m1,dz})}, 8:function(){throw Error('must not run')}})`, c);
  const cache = {};
  const require = id => { if (!cache[id]) { cache[id] = {}; factories[id](null, cache[id]); } return cache[id]; };
  require.m = factories;
  c.window.webpackChunksteamui = {push: entry => entry[2](require)};
  assert.equal(vm.runInContext(source, c)([]), 'webpack');
  check(c.window, require(7), 'webpack');
}
{ // userCollections: never read before the cloud collections exist, recovered when MobX cached the early exception
  const js = readFileSync(new URL('../src/js.rs', import.meta.url), 'utf8');
  const expr = js.match(/USER_COLLECTIONS: &str = r#"(.*?)"#;/s)[1];
  const store = early => vm.runInNewContext(`class S{get userCollections(){if(!this.raw)throw TypeError('undefined');return this.raw}};
    const s=new S(); Object.defineProperty(s,'userCollections',{get(){reads++; throw TypeError('cached')}}); let reads=0;
    s.m_mapCollectionsFromStorage=${early ? 'undefined' : '{}'}; s.raw=[1,2]; var collectionStore=s; const v=${expr}; ({v:[...v],reads})`);
  assert.deepEqual([store(true).v.length, store(true).reads], [0, 0]);
  assert.deepEqual([...store(false).v], [1, 2]);
}
console.log('module resolver contract PASS');
