// Settings pages whose values are not plain client settings: Compatibility, Remote Play, Accessibility, Keyboard; also the selectors of System and Downloads.
// Evaluates to the page's facts, or null for what this client does not offer. A command changes one value first.
(async (page, c) => {
  const ok = (r, what) => { if (!r.BSuccess()) throw new Error(what + ': result ' + r.GetEResult()); return r; };
  const pause = () => new Promise((r) => setTimeout(r, 100));
  const CHANNELS = [{ id: 'stable', branch: 1, beta: false }, { id: 'beta', branch: 3, beta: true }, { id: 'preview', branch: 5, beta: true }];
  const STABLE = ['Steam Deck Stable', 'Steam Frame Hotfix'];
  const BETA = ['Steam Deck Beta', 'Steam Beta Update', 'Steam Families Beta', 'Steam Internal Beta Client', 'Steam Deck Internal Beta', 'Steam Frame Hotfix Preview'];
  const betaId = (x, beta) => x.vecAvailableClientBetas?.find((b) => (beta ? BETA : STABLE).includes(b.strName))?.nBetaID;
  // true = a known beta client, false = the stable one, null = something else
  const clientBeta = (x, id) => {
    const name = x.vecAvailableClientBetas?.find((b) => b.nBetaID === id)?.strName;
    return id === -1 || STABLE.includes(name) ? false : BETA.includes(name) ? true : null;
  };
  const read = {
    // sp.js CompatManagerStore: aliases first, then the tools; old and unusable ones only with "show all"
    compatibility: async () => {
      const x = ok(await window.__dsW('CompatManager.GetCompatTools#1').GetCompatTools({}), 'CompatManager').Body().toObject();
      const names = [...(x.aliases ?? []).map((a) => ({ id: a.alias, name: a.display_name })),
        ...(x.tools ?? []).map((t) => ({ id: t.name, name: t.display_name, hidden: !t.is_active && !!(t.is_legacy || t.is_incompatible) }))];
      return { tools: names, selected: x.selected_tool_identifier ?? '', standard: names.find((t) => t.id === x.default_tool_identifier)?.name ?? null };
    },
    remoteplay: async () => {
      const S = window.RemotePlayStore_SteamUI, x = S?.settings;
      if (typeof x?.bRemotePlayEnabled !== 'boolean') return null;
      return { enabled: x.bRemotePlayEnabled, locked: !!x.bRemotePlayDisabledBySystemPolicy, scope: x.eRemotePlayP2PScope ?? null,
        devices: (S.devices ?? []).map((d) => ({ name: d.clientName, status: d.status })) };
    },
    accessibility: async () => {
      const looks = await window.__dsW('Gamescope.GetState#1').GetState({}).then((r) => {
        const x = r.BSuccess() ? r.Body().toObject().state : null;
        return x?.is_look_supported && x.look_names ? [...x.look_names] : null;
      }).catch(() => null);
      const A = window.__dsW('Audio.GetSupportedFeatures#1');
      const mono = await (async () => {
        const f = await A.GetSupportedFeatures({});
        if (!f.BSuccess() || !f.Body().mono_downmix()) return null;
        const m = await A.GetMonoDownmixEnabled({});
        return m.BSuccess() ? !!m.Body().enabled() : null;
      })().catch(() => null);
      return { looks, mono };
    },
    // Language, download region, system update channel (sp.js: a channel is an OS branch together with a client beta)
    selectors: async () => {
      const x = window.settingsStore?.settings, C = window.settingsStore?.clientSettings, S = SteamClient.Settings, U = SteamClient.Updates;
      if (!x) return null;
      const out = { language: null, region: null, channel: null };
      const languages = await S.GetAvailableLanguages();
      if (languages?.length) out.language = { now: await S.GetCurrentLanguage(), list: languages.map((l) => ({ id: l.strShortName })) };
      if (x.vecValidDownloadRegions?.length) out.region = { now: C?.download_region ?? null, list: x.vecValidDownloadRegions.map((r) => ({ id: r.nRegionID, name: r.strRegionName })) };
      const branches = U?.SelectOSBranch && x.bChangeBetaEnabled !== false ? await U.GetOSBranchList() : [];
      if (branches?.length) {
        const beta = clientBeta(x, x.nSelectedBetaID ?? -1), branch = (await U.GetCurrentOSBranch())?.eBranch;
        out.channel = { now: CHANNELS.find((c) => c.branch === branch && c.beta === beta)?.id ?? null,
          list: CHANNELS.filter((c) => branches.some((b) => b.eBranch === c.branch) && (!c.beta || betaId(x, true) !== undefined)).map((c) => ({ id: c.id })) };
      }
      return out;
    },
    // sp.js KeyboardPersonalization; it saves itself when a value changes
    keyboard: async () => {
      const K = window.__dsW('KeyboardSettings');
      return { haptic: K.HapticPreset, scale: K.TrackPadTypingInputScale, trigger: K.TrackpadTypingTriggerAsClick, layouts: [...(K.GetKeyboardLayoutSettings()?.selectedLayouts ?? [])] };
    },
  }[page];
  if (!c) return read();
  const R = SteamClient.RemotePlay;
  const [write, field] = {
    tool: [async () => ok(await window.__dsW('CompatManager.GetCompatTools#1').SpecifyCompatTool({ tool_name: c.value }), 'SpecifyCompatTool'), 'selected'],
    enabled: [() => R.SetRemotePlayEnabled(c.value), 'enabled'],
    language: [() => SteamClient.Settings.SetCurrentLanguage(c.value), 'language'],
    region: [() => {
      const M = window.__dsW('CMsgClientSettings');
      return SteamClient.Settings.SetSetting(M.fromObject({ download_region: c.value }).serializeBase64String());
    }, 'region'],
    channel: [async () => {
      const x = window.settingsStore.settings, to = CHANNELS.find((v) => v.id === c.value), m = new (window.__dsW('CMsgSelectOSBranchParams'))();
      m.set_branch(to.branch);
      await SteamClient.Updates.SelectOSBranch(m.serializeBase64String());
      SteamClient.Settings.SelectClientBeta(betaId(x, to.beta) ?? -1);
    }, 'channel'],
    p2p: [() => R.SetStreamingP2PScope(c.value), 'scope'],
    haptic: [() => window.__dsW('KeyboardSettings').SetHapticSettings(c.value), 'haptic'],
    scale: [() => { window.__dsW('KeyboardSettings').TrackPadTypingInputScale = c.value; }, 'scale'],
    trigger: [() => { window.__dsW('KeyboardSettings').TrackpadTypingTriggerAsClick = c.value; }, 'trigger'],
    layouts: [() => window.__dsW('KeyboardSettings').SetValidKeyboardLayouts([...c.value]), 'layouts'],
    mono: [async () => ok(await window.__dsW('Audio.GetSupportedFeatures#1').SetMonoDownmixEnabled({ enabled: c.value }), 'SetMonoDownmixEnabled'), 'mono'],
  }[c.key];
  await write();
  let now = null;
  for (let i = 0; i < 15; i++) {
    now = await read();
    const is = page === 'selectors' ? now?.[field]?.now : now?.[field];
    if (JSON.stringify(is) === JSON.stringify(c.value)) break;
    await pause();
  }
  return now;
})(__PAGE__, __COMMAND__)
