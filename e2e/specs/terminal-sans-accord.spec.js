// Terminal local : pas de shell sans l'accord donné dans une boîte native,
// que la page ne peut pas remplir. La suite ne pose cet accord
// (AVASH_E2E_TERMINAL_LOCAL) que pour `terminal-local.spec.js`, joué juste
// avant ce fichier : ici l'application doit être repartie sans lui, comme chez
// l'utilisateur qui n'a rien accepté. Le scénario joue une page qui
// appellerait le cœur d'elle-même : l'ouverture est refusée et rien ne
// s'ouvre. Il ne demande pas la boîte, qu'aucun pilote ne saurait fermer.
describe("Terminal local : aucun shell sans accord natif", () => {
  /** Appelle une commande du cœur depuis la page et rend ce qu'elle répond. */
  async function appeler(commande, args) {
    await browser.execute((c, a) => {
      window.__reponseLocale = null;
      window.__TAURI_INTERNALS__.invoke(c, a).then(
        (v) => { window.__reponseLocale = { rendu: v ?? null }; },
        (e) => { window.__reponseLocale = { refus: String(e) }; },
      );
    }, commande, args);
    let reponse = null;
    await browser.waitUntil(async () => (reponse = await browser.execute(() => window.__reponseLocale)) !== null,
      { timeout: 10000, timeoutMsg: `le cœur n'a pas répondu à ${commande}` });
    return reponse;
  }

  it("l'accord de la suite ne passe pas d'un fichier de scénarios au suivant", async () => {
    // Le rapport de « Signaler un problème » nomme chaque variable AVASH_*
    // posée : celles de la suite y sont (contrôle), celle de l'accord non.
    const rapport = (await appeler("signalement_apercu", {})).rendu;
    expect(rapport).toContain("AVASH_E2E_DOSSIER_DOC");
    expect(rapport).not.toContain("AVASH_E2E_TERMINAL_LOCAL");
  });

  it("le cœur refuse l'ouverture demandée par la page, avec ou sans shell désigné", async () => {
    const shells = (await appeler("local_shells", {})).rendu ?? [];
    for (const shell of [null, ...shells.slice(0, 1).map((s) => s.id)]) {
      const reponse = await appeler("local_open", { id: 990001, shell, cols: 80, rows: 24 });
      expect(reponse.rendu).toBeUndefined();
      expect(reponse.refus).toContain("Terminal local refusé");
    }
    // Aucune session derrière ce numéro : rien à qui écrire.
    const ecriture = await appeler("pty_write", { id: 990001, data: "id\r" });
    expect(ecriture.refus).toBeDefined();
    expect((await $$(".tab")).length).toBe(0);
  });
});
