// Settings -> Audio: Steam's device list and choice (sp.js audio store and its device drop-down).
// Direction: 0 input, 1 output. An override of -1 = automatic choice.
(async (c) => {
  const A = SteamClient.System.Audio;
  const state = async () => {
    const r = await A.GetDevices();
    if (!r?.vecDevices) return null;
    const list = (has) => r.vecDevices.filter((d) => d[has]).map((d) => ({ id: d.id, name: d.sName }));
    return {
      1: { devices: list('bHasOutput'), active: r.activeOutputDeviceId, override: r.overrideOutputDeviceId },
      0: { devices: list('bHasInput'), active: r.activeInputDeviceId, override: r.overrideInputDeviceId },
    };
  };
  if (!c) return state();
  if (c.id === -1) await A.ClearDefaultDeviceOverride(c.dir);
  else await A.SetDefaultDeviceOverride(c.id, c.dir);
  // The list follows the sound server with a delay.
  let now = null;
  for (let i = 0; i < 10; i++) {
    now = await state();
    if (now && now[c.dir].override === c.id) break;
    await new Promise((r) => setTimeout(r, 100));
  }
  return now;
})(__COMMAND__)
