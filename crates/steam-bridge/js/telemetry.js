// SteamOS crash and log collection (sp.js module 47269: SteamOSSLS.GetState / SetEnabled / SetPluginEnabled).
// Answers {enabled, "<plugin type>": on}; a plugin is null while the collection is off (Steam disables its switch then),
// and the whole answer is null where the service does not exist.
(async (c) => {
  const S = window.__dsW('SteamOSSLS.GetState#1');
  const state = async () => {
    const reply = await S.GetState({});
    const x = reply.BSuccess() ? reply.Body().toObject().state : null;
    if (!x || !x.is_available) return null;
    const out = { enabled: x.is_enabled === true };
    for (const p of x.plugins ?? []) if (p.is_available) out[p.etype] = out.enabled ? p.is_enabled === true : null;
    return out;
  };
  if (!c) return state();
  const reply = c.key === 'enabled' ? await S.SetEnabled({ enabled: c.on }) : await S.SetPluginEnabled({ etype: Number(c.key), enabled: c.on });
  if (!reply.BSuccess()) throw new Error('SteamOSSLS: result ' + reply.GetEResult());
  // The service applies the change after it has answered.
  for (let i = 0; i < 10; i++) {
    const now = await state();
    if (now && now[c.key] === c.on) return now;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error('SteamOSSLS: the change was not applied');
})(__COMMAND__)
