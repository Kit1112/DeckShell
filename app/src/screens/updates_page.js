// Steam's own updater (window.UpdateStore, the object behind the stock «Updates» field). ACTION: "read" | "check" | "apply".
// BIOS (type 3) is never applied from here: stock asks for it in a dialog of its own UI, which DeckShell does not show.
(() => {
    const m = window.UpdateStore && UpdateStore.m_updater;
    if (!m || !m.m_updateState) return null;
    const ignore = async () => {}, act = ACTION;
    if (act === "check") { m.CheckForUpdates(ignore); return true; }
    if (act === "apply") {
        if (m.m_updateState.state !== 4) return false;
        const types = m.GetAvailableTypes().filter(t => t !== 3);
        if (!types.length) return false;
        if (m.GetRecheckUpdateTypes) m.ApplyUpdate(types, m.GetRecheckUpdateTypes(), ignore); else m.ApplyUpdate(types, ignore);
        return true;
    }
    const s = m.m_updateState, list = (s.update_check_results || []).filter(r => r.available);
    return {
        state: s.state || 0,
        available: list.map(r => ({type: r.type, version: (r.version || "").trim()})),
        percent: m.GetProgressPercent(),
        checked: m.GetLastCheckTime() || 0,
        check_error: m.GetMostSpecificCheckResult() || 1,
        apply_error: m.GetMostSpecificApplyResult() || 1,
    };
})()
