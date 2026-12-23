// Finds Steam's internal objects by what they ARE (RPC names, methods, protobuf class names), never by module ids or
// minified export names: those change with every Steam build. Installed once per SharedJSContext as window.__dsW.
//
// Sources, both read-only:
//  * webpack clients (until Nov 2026): the exports of webpackChunksteamui's already registered modules;
//  * ES module clients (since Dec 2026, no webpack): the top-level scope of Steam's main chunk, which the bridge reads
//    through the DevTools debugger ([[Scopes]] of a store method) and passes in as `scopes`.
(function (scopes) {
  const src = f => { try { return Function.prototype.toString.call(f); } catch (_) { return ''; } };
  const fn = v => typeof v === 'function', obj = v => v !== null && typeof v === 'object';
  const proto = (v, m) => fn(v) && !!v.prototype && m in v.prototype;
  let req = null;
  if (window.webpackChunksteamui) window.webpackChunksteamui.push([[Symbol()], {}, r => { req = r; }]);
  function* legacy() {
    // Only factories whose text mentions the wanted marker are instantiated (webpack caches them, as Steam itself does).
    for (const id of Object.keys(req.m)) yield [id, src(req.m[id])];
  }
  function values(marker) {
    const out = [];
    if (req) for (const [id, text] of legacy()) {
      if (!text.includes(marker)) continue;
      try { const e = req(id); if (e) { if (fn(e)) out.push(e); for (const k of Object.keys(e)) { try { out.push(e[k]); } catch (_) {} } } } catch (_) {}
    }
    for (const s of scopes || []) for (const k of Object.getOwnPropertyNames(s)) { let v; try { v = s[k]; } catch (_) { continue; } if (v != null) out.push(v); }
    return out;
  }
  // A generated service object: one of its methods sends `rpc` ("Service.Method#1").
  const service = (rpc) => [rpc, v => {
    const m = rpc.replace(/^.*\./, '').replace(/#.*/, '');
    return (obj(v) || fn(v)) && fn(v[m]) && src(v[m]).includes(rpc);
  }];
  const message = name => [name, v => proto(v, 'getClassName') && src(v.prototype.getClassName).includes(name) && v.prototype.getClassName() === name];
  const text = (marker, ...more) => [marker, v => fn(v) && [marker, ...more].every(s => src(v).includes(s))];
  const T = {
    SystemPerfStore: ['SetFPSLimit', v => proto(v, 'SetFPSLimit') && fn(v.Get)],
    SystemStore: ['SetIdleBacklightDimSeconds', v => proto(v, 'SetIdleBacklightDimSeconds') && fn(v.Get)],
    SteamOSManager: service('SteamOSManager.GetState#1'),
    PublishedFile: service('PublishedFile.GetUserVoteSummary#1'),
    MobileDevice: service('MobileDevice.HasMobileDevice#1'),
    GameRecording: service('GameRecording.GetPlatformCapabilities#1'),
    ControllerManager: ['StartControllerStateFlow#1', v => (obj(v) || fn(v)) && fn(v.StartControllerStateFlow)],
    InstallStore: ['SetInstallFolderIndexAndStartInstall', v => obj(v) && 'SetInstallFolderIndexAndStartInstall' in v],
    Request: ['InitFromObject', v => fn(v) && fn(v.Init) && fn(v.InitFromObject)],
    CreateGroupDialog: ['CreateChatDialog', v => fn(v) && v.length >= 3 && src(v).startsWith('function') && src(v).includes('CreateChatDialog')],
    // (controllerType, vendorId, productId) => default stick deadzone
    ControllerDeadzone: ['829', v => fn(v) && v.length === 3 && /==\s*829/.test(src(v)) && /return\s*(8192|8e3)/.test(src(v))],
    KeyboardSettings: ['SetHapticSettings', v => obj(v) && fn(v.SetHapticSettings) && fn(v.GetKeyboardLayoutSettings)],
    HardwareUpdate: service('HardwareUpdate.CheckForUpdates#1'),
    WorkshopVote: text('Invalid direction', 'sharedfiles/', 'voteup'),
    GameID: ['BIsShortcut', v => proto(v, 'ConvertTo64BitString') && proto(v, 'BIsShortcut')],
    PhoneUpload: text('tempcloud/beginfileupload/', 'dataToUpload'),
    ClipExport: ['clipSummary', v => fn(v) && v.length <= 2 && /^(async )?function/.test(src(v)) && /strFilePath/.test(src(v)) && /clipSummary/.test(src(v)) && /strExportPath/.test(src(v))],
  };
  const cache = new Map(), born = performance.now();
  window.__dsW = (name) => {
    if (cache.has(name)) return cache.get(name);
    const [marker, test] = T[name] || (/^C[A-Z]\w+$/.test(name) ? message(name) : /#\d+$/.test(name) ? service(name) : [name, null]);
    if (!test) throw new Error('Unknown Steam module ' + name);
    const hits = [...new Set(values(marker).filter(v => { try { return test(v); } catch (_) { return false; } }))];
    if (!hits.length) {
      // The scope is a snapshot. Let the bridge take a new one, at most once a minute.
      if (performance.now() - born > 60000) window.__dsW = null;
      throw new Error('Steam module not found: ' + name);
    }
    cache.set(name, hits[0]);
    return hits[0];
  };
  window.__dsW.version = @VERSION@;
  window.__dsW.source = req ? 'webpack' : (scopes && scopes.length ? 'esm' : 'none');
  return window.__dsW.source;
})
