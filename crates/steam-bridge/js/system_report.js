// Steam builds the report and writes it to the Desktop itself (the same two calls as its System Report dialog, sp.js SystemReportStore).
// Nothing is sent to Valve: `Report.Submit` is not called. The reply is CMsgGenerateSystemReportReply { string report_id = 1 }.
(async () => {
  const report = globalThis.SteamClient?.System?.Report;
  if (!report?.GenerateSystemReport || !report.SaveToDesktop) return "unavailable";
  const made = await report.GenerateSystemReport();
  if (made?.result !== 1) return "failed";
  const raw = made.reply;
  const bytes = typeof raw === "string" ? Uint8Array.from(atob(raw), c => c.charCodeAt(0)) : new Uint8Array(raw ?? []);
  let at = 1, size = 0, shift = 0;
  if (bytes[0] !== 0x0a) return "failed";
  do { size |= (bytes[at] & 0x7f) << shift; shift += 7; } while (bytes[at++] & 0x80);
  const id = String.fromCharCode(...bytes.subarray(at, at + size));
  if (!id || id.length !== size) return "failed";
  return (await report.SaveToDesktop(id))?.result === 1 ? "saved" : "failed";
})()
