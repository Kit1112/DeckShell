// Two per-game switches that live behind Steam's service calls (sp.js: "Mark as Private", per-game recording).
// Reads answer null when Steam's reply is not understood: the caller then shows nothing instead of a guess.
(async (c) => {
  const W = window.__dsW;
  if (c.kind === 'private') {
    // sp.js useSetPrivate: ToggleAppPrivacy { appids, private }; the Properties page sends the DLC with the game.
    const request = W('Request').Init(W('CAccountPrivateApps_ToggleAppPrivacy_Request'));
    const dlc = c.dlc ? (window.appDetailsStore?.GetAppDetails(c.id)?.vecDLC ?? []).map(d => d.unAppID) : [];
    const ids = [c.id, ...dlc];
    request.Body().set_appids(ids.slice());
    request.Body().set_private(c.on);
    const reply = await W('AccountPrivateApps.ToggleAppPrivacy#1').ToggleAppPrivacy(window.cm.GetServiceTransport(), request);
    if (!reply.BSuccess()) throw new Error('ToggleAppPrivacy: ' + reply.GetErrorMessage());
    // Steam's page updates its own list after success; do the same, so that the menu and Steam agree at once.
    const store = window.appStore;
    if (store?.m_setPrivateApps && typeof store.UpdatePrivateApps === 'function') {
      const all = new Set(store.m_setPrivateApps);
      for (const id of ids) { if (c.on) all.add(id); else all.delete(id); }
      store.UpdatePrivateApps(all);
    }
    return true;
  }
  const recording = W('GameRecording');
  if (c.kind === 'recording') {
    const reply = await recording.GetPerGameSettings({});
    if (reply.GetEResult() !== 1) return null;
    // No entry for the game means Steam's default: recorded.
    const own = (reply.Body().toObject().settings ?? []).find(s => String(s.gameid) === c.gameid);
    return own ? own.enabled === true : true;
  }
  if (c.kind === 'set-recording') {
    const reply = c.on
      ? await recording.DeletePerGameSettings({ gameid: c.gameid })
      : await recording.SetPerGameSettings({ game_settings: { gameid: c.gameid, enabled: false } });
    if (reply.GetEResult() !== 1) throw new Error('per-game recording: result ' + reply.GetEResult());
    return true;
  }
  throw new Error('unknown command');
})(__COMMAND__)
