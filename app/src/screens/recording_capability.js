// Read-only call used by Steam's Game Recording settings page. Unknown or ambiguous
// module/service replies must not be mistaken for capability support.
(async () => {
  try {
    const reply = await window.__dsW('GameRecording').GetPlatformCapabilities({});
    if (reply?.GetEResult?.() !== 1) return null;
    const value = reply.Body()?.per_process_audio_capture?.();
    return typeof value === 'boolean' ? value : null;
  } catch (_) { return null; }
})()
