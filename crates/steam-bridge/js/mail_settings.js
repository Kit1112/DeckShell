// E-mail subscriptions of the account (sp.js 552535 `R1` reads, 552646 `n1` writes; UserAccount.*OptOutEmailOptions).
// Answers {all: "no marketing mail at all", "<ENotificationEmail>": subscribed | null}: null while `all` is on, as in Steam.
(async (c) => {
  const W = window.__dsW, NAMES = {
    1: 'wishlist_sales', 2: 'seasonal_promo', 3: 'wishlist_releases', 5: 'curator_connect', 6: 'creator_home_releases', 7: 'in_library_events',
    8: 'loyalty_awards_received', 9: 'partner_messages', 10: 'year_in_review', 11: 'wishlist_demo_releases', 12: 'creator_home_demo_releases',
    13: 'season_pass_ship', 14: 'roadmap_ship',
  };
  const S = W('UserAccount.GetOptOutEmailOptions#1');
  const call = async (method, name, fill) => {
    const request = W('Request').Init(W(name));
    if (fill) fill(request.Body());
    const reply = await S[method](window.cm.GetServiceTransport(), request);
    if (!reply.BSuccess()) throw new Error(`${method}: result ${reply.GetEResult()}`);
    return reply.Body().toObject();
  };
  const now = await call('GetOptOutEmailOptions', 'CUserAccount_GetOptOutEmailOptions_Request');
  if (c) {
    if (c.key !== 'all' && !NAMES[c.key]) throw new Error('unknown subscription');
    // One request carries every subscription: all but the changed one go back as they have just been read.
    await call('SetOptOutEmailOptions', 'CUserAccount_SetOptOutEmailOptions_Request', (b) => {
      b.set_opt_out_all(c.key === 'all' ? c.on : !!now.opt_out_all);
      for (const [id, name] of Object.entries(NAMES)) b[`set_opt_out_${name}`](id === c.key ? !c.on : !!now[`opt_out_${name}`]);
      // Steam's page always sends these three
      for (const name of ['greenlight_releases', 'next_fest_starts', 'theme_sale_starts']) b[`set_opt_out_${name}`](true);
    });
    return true;
  }
  const all = !!now.opt_out_all;
  return { all, fixed: true, ...Object.fromEntries(Object.entries(NAMES).map(([id, name]) => [id, all ? null : !now[`opt_out_${name}`]])) };
})(__COMMAND__)
