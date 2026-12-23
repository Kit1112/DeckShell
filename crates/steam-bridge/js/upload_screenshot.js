// Uploads one local screenshot, found by its file name. sp.js 445229 (list in ranges), 445773 (upload).
// Answers "uploaded", "already", "missing" or "failed".
(async ({ file, app, visibility }) => {
  const S = SteamClient.Screenshots;
  const count = await S.GetAllAppsLocalScreenshotsCount();
  const named = [];
  for (let from = 0; from < count; from += 1000) {
    for (const shot of await S.GetAllAppsLocalScreenshotsRange(from, Math.min(count, from + 1000) - 1)) {
      const path = String(shot.strUrl || '').split(/[?#]/)[0];
      if (path.slice(path.lastIndexOf('/') + 1) === file) named.push(shot);
    }
  }
  // The name is only a time stamp: two games may share it. The game decides then; a wrong picture is never uploaded.
  const shot = named.length === 1 ? named[0] : named.find((x) => String(x.strGameID) === String(app));
  if (!shot) return 'missing';
  if (shot.bUploaded) return 'already';
  return (await S.UploadLocalScreenshot(shot.strGameID, shot.hHandle, visibility)) ? 'uploaded' : 'failed';
})(__REQUEST__)
