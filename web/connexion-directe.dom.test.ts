// @vitest-environment jsdom
// « Connexion directe » face à une clé d'hôte changée : comme le chemin par
// alias, elle demande la boîte native (`ssh_accord_cle_changee`) pour
// l'onglet de la tentative, puis fait un seul nouvel essai, et aucun marqueur
// interne `[AVASH_…]` n'apparaît dans le message affiché. La page ne choisit
// ni l'hôte ni le port de l'oubli.
import { describe, it, expect, beforeEach, vi } from "vitest";
import { t } from "./i18n";
import { EchecOuverture } from "./filters";

// Valeur de test, hors littéral « password: "…" » (faux positif des détecteurs de secrets).
const MDP = ["mdp", "de", "test"].join("-");

const invoke = vi.hoisted(() => vi.fn());
const openManualSession = vi.hoisted(() => vi.fn());
const askConfirm = vi.hoisted(() => vi.fn());
const openDoom = vi.hoisted(() => vi.fn());
const openLocal = vi.hoisted(() => vi.fn());
const askPassword = vi.hoisted(() => vi.fn());
const openRdp = vi.hoisted(() => vi.fn());
const closeSession = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
// Les modules testés câblent des écouteurs sur ./main et ./rdp à l'import ;
// on les remplace pour n'exercer que la soumission du formulaire.
vi.mock("./main", () => ({
  loadHosts: vi.fn(),
  openManualSession,
  closeSession,
  openDoom,
  openLocal,
  openSerie: vi.fn(),
}));
vi.mock("./rdp", () => ({
  choisirDossierPartage: vi.fn(),
  openRdp,
}));
vi.mock("./dialogues", () => ({ askConfirm, askPassword }));

/** Formulaire manuel complet : `manualSubmit` et sa fermeture lisent beaucoup
 *  de champs (proto, auth, lignes cachées) ; on reproduit la structure. */
function monterDom() {
  document.body.innerHTML = `
    <button id="manual-btn"></button>
    <div id="manual-modal">
      <form id="manual-form">
        <label class="radio"><input type="radio" name="proto" value="ssh" checked /></label>
        <label class="radio"><input type="radio" name="proto" value="rdp" /></label>
        <label class="radio"><input type="radio" name="proto" value="vnc" /></label>
        <label class="radio"><input type="radio" name="proto" value="serie" /></label>
        <label class="radio"><input type="radio" name="proto" value="local" /></label>
        <p id="m-vnc-hint" hidden></p>
        <label id="m-addr-row"><input id="m-addr" value="" /></label>
        <label id="m-port-row"><input id="m-port" value="" /></label>
        <label id="m-user-row"><input id="m-user" value="" /></label>
        <label id="m-serie-row" hidden><input id="m-serie-chemin" list="m-serie-ports" /><datalist id="m-serie-ports"></datalist><select id="m-serie-vitesse"><option value="115200">115200</option></select><span id="m-serie-hint"></span></label>
        <label id="m-serie-vitesse-row" hidden></label>
        <label id="m-local-row" hidden><select id="m-local-shell"></select><span id="m-local-hint"></span></label>
        <div id="m-auth-switch">
          <label class="radio"><input type="radio" name="auth" value="password" checked /></label>
          <label class="radio"><input type="radio" name="auth" value="key" /></label>
        </div>
        <label id="m-password-row"><input id="m-password" value="" /></label>
        <label id="m-key-row" hidden><input id="m-key" value="" /></label>
        <label id="m-rdp-remember-row" hidden><input type="checkbox" id="m-rdp-remember" /></label>
        <label id="m-rdp-save-row" hidden><input type="checkbox" id="m-rdp-save" /></label>
        <label id="m-rdp-name-row" hidden><input id="m-rdp-name" /></label>
        <label id="m-rdp-partage-row" hidden><input id="m-rdp-partage" /><button type="button" id="m-rdp-partage-choisir"></button></label>
        <label class="check" id="m-save-row"><input type="checkbox" id="m-save" /></label>
        <label id="m-alias-row" hidden><input id="m-alias" value="" /></label>
        <p id="m-error" hidden></p>
        <button id="m-cancel"></button>
        <button type="submit" id="m-submit">Se connecter</button>
      </form>
    </div>`;
}

const HOST_KEY_CHANGED = "[AVASH_HOST_KEY_CHANGED] LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.7:22.";
const PASSWORD_REQUIRED = "[AVASH_PASSWORD_REQUIRED] Aucune méthode d'authentification n'a abouti.";

/** Renseigne l'adresse et déclenche la soumission SSH (sans enregistrement). */
async function soumettre(manualSubmit: (ev: Event) => Promise<void>) {
  (document.getElementById("m-addr") as HTMLInputElement).value = "10.0.0.7";
  (document.getElementById("m-user") as HTMLInputElement).value = "root";
  await manualSubmit(new Event("submit"));
}

describe("connexion directe : clé d'hôte changée", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    askConfirm.mockReset();
    monterDom();
  });

  it("demande la boîte native pour l'onglet de la tentative, puis relance une fois", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    // Premier essai refusé (clé changée, onglet 7), second essai accepté après l'accord natif.
    openManualSession.mockRejectedValueOnce(new EchecOuverture(HOST_KEY_CHANGED, 7)).mockResolvedValueOnce(undefined);
    invoke.mockResolvedValue(true);

    await soumettre(manualSubmit);

    // Aucune boîte de la page : la question est native.
    expect(askConfirm).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledWith("ssh_accord_cle_changee", { id: 7, anglais: expect.any(Boolean) });
    expect(invoke).not.toHaveBeenCalledWith("known_hosts_forget", expect.anything());
    // Un seul nouvel essai : deux appels au total (échec + reprise).
    expect(openManualSession).toHaveBeenCalledTimes(2);
    // Pas de ré-enregistrement de l'hôte (case décochée) : aucun host_save.
    expect(invoke).not.toHaveBeenCalledWith("host_save", expect.anything());
  });

  it("refus dans la boîte native : message propre, sans marqueur, pas de reprise", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockRejectedValueOnce(new EchecOuverture(HOST_KEY_CHANGED, 7));
    invoke.mockResolvedValue(false);

    await soumettre(manualSubmit);

    const erreur = document.getElementById("m-error") as HTMLElement;
    expect(erreur.hidden).toBe(false);
    expect(erreur.textContent).not.toContain("[AVASH_");
    expect(erreur.textContent).toContain("LA CLÉ D'HÔTE A CHANGÉ");
    expect(openManualSession).toHaveBeenCalledTimes(1);
  });

  it("accord donné mais clé non remplacée : la raison se dit", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockRejectedValueOnce(new EchecOuverture(HOST_KEY_CHANGED, 7));
    invoke.mockRejectedValue("disque plein");

    await soumettre(manualSubmit);

    expect((document.getElementById("m-error") as HTMLElement).textContent).toContain("disque plein");
    expect(openManualSession).toHaveBeenCalledTimes(1);
  });

  it("sans numéro d'onglet, rien n'est demandé ni repris", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockRejectedValueOnce(new Error(HOST_KEY_CHANGED));

    await soumettre(manualSubmit);

    expect(invoke).not.toHaveBeenCalledWith("ssh_accord_cle_changee", expect.anything());
    expect(openManualSession).toHaveBeenCalledTimes(1);
    expect((document.getElementById("m-error") as HTMLElement).hidden).toBe(false);
  });
});

describe("connexion directe : autres marqueurs nettoyés", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    askConfirm.mockReset();
    monterDom();
  });

  it("un mot de passe requis n'affiche jamais le marqueur brut", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockRejectedValueOnce(new Error(PASSWORD_REQUIRED));

    await soumettre(manualSubmit);

    const erreur = document.getElementById("m-error") as HTMLElement;
    expect(erreur.hidden).toBe(false);
    expect(erreur.textContent).not.toContain("[AVASH_");
    // askConfirm ne concerne que la clé d'hôte : pas de proposition d'oubli ici.
    expect(askConfirm).not.toHaveBeenCalled();
  });
});

// host_save précède la connexion : après un échec, un second envoi ne doit pas
// rappeler host_save, qu'append_host refuserait (« déjà déclaré »).
describe("connexion directe : enregistrement puis connexion échouée", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    askConfirm.mockReset();
    monterDom();
  });

  /** Coche « Enregistrer », saisit un alias, adresse et utilisateur, soumet. */
  async function soumettreAvecEnregistrement(manualSubmit: (ev: Event) => Promise<void>) {
    (document.getElementById("m-addr") as HTMLInputElement).value = "10.0.0.7";
    (document.getElementById("m-user") as HTMLInputElement).value = "root";
    (document.getElementById("m-save") as HTMLInputElement).checked = true;
    (document.getElementById("m-alias") as HTMLInputElement).value = "prod";
    await manualSubmit(new Event("submit"));
  }

  it("décoche la case après l'enregistrement et ne rappelle plus host_save au second essai", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    // host_save réussit ; la connexion échoue une fois (mot de passe faux) puis aboutit.
    invoke.mockResolvedValue(1);
    openManualSession
      .mockRejectedValueOnce(new Error("Authentification refusée."))
      .mockResolvedValueOnce(undefined);

    await soumettreAvecEnregistrement(manualSubmit);

    const save = document.getElementById("m-save") as HTMLInputElement;
    const erreur = document.getElementById("m-error") as HTMLElement;
    // L'hôte est enregistré : la case est décochée pour ne pas le réécrire…
    expect(save.checked).toBe(false);
    // …et le message rappelle que l'enregistrement a bien eu lieu.
    expect(erreur.hidden).toBe(false);
    expect(erreur.textContent).toContain(t("cd-hote-enregistre"));
    expect(erreur.textContent).toContain("Authentification refusée.");
    const appelsSave1 = invoke.mock.calls.filter((c) => c[0] === "host_save");
    expect(appelsSave1).toHaveLength(1);
    // L'alias saisi est passé à la session : l'onglet porte « prod ».
    expect(openManualSession).toHaveBeenLastCalledWith(expect.anything(), "prod", expect.any(Function));

    // Second submit (mot de passe corrigé) : plus de host_save, la connexion passe.
    await manualSubmit(new Event("submit"));
    const appelsSave2 = invoke.mock.calls.filter((c) => c[0] === "host_save");
    expect(appelsSave2).toHaveLength(1);
    expect(openManualSession).toHaveBeenCalledTimes(2);
    // L'onglet du nouvel essai garde « prod » : l'hôte est enregistré sous ce
    // nom même si la case a été décochée entre-temps.
    expect(openManualSession).toHaveBeenLastCalledWith(expect.anything(), "prod", expect.any(Function));
  });
});

// Une énumération des ports série en échec (droits sur /dev, libudev absent)
// n'est pas « Aucun port série détecté » : `serie_ports` rend l'erreur et le
// formulaire la dit.
describe("connexion directe : ports série", () => {
  beforeEach(() => {
    invoke.mockReset();
    monterDom();
  });

  const indication = () => document.getElementById("m-serie-hint") as HTMLElement;

  it("le_formulaire_dit_quand_l_enumeration_echoue", async () => {
    const { manualOpen } = await import("./connexion-directe");
    invoke.mockImplementation((cmd: string) =>
      // L'invoke de Tauri rejette avec le `Err(String)` de la commande, pas avec
      // un `Error` : le test reproduit cette forme.
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
      cmd === "serie_ports" ? Promise.reject("libudev introuvable") : Promise.resolve(cmd === "local_shells" ? [] : null),
    );

    manualOpen();

    await vi.waitFor(() => expect(indication().textContent).toContain("libudev introuvable"));
    expect(indication().textContent).toBe(t("serie-enumeration-impossible", { e: "libudev introuvable" }));
    expect(indication().textContent).not.toBe(t("serie-aucun-port"));
  });

  it("une énumération vide dit toujours qu'aucun port n'est détecté", async () => {
    const { manualOpen } = await import("./connexion-directe");
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "serie_ports" || cmd === "local_shells" ? [] : null));

    manualOpen();

    await vi.waitFor(() => expect(indication().textContent).toBe(t("serie-aucun-port")));
  });

  it("les ports trouvés remplissent la liste proposée et l'indication", async () => {
    const { manualOpen } = await import("./connexion-directe");
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "serie_ports" ? [{ chemin: "/dev/ttyUSB0", description: "FT232R" }] : cmd === "local_shells" ? [] : null),
    );

    manualOpen();

    await vi.waitFor(() => expect(indication().textContent).toBe(t("serie-ports-trouves", { n: 1 })));
    const options = [...document.querySelectorAll<HTMLOptionElement>("#m-serie-ports option")];
    expect(options.map((o) => o.value)).toEqual(["/dev/ttyUSB0"]);
    expect(options[0].label).toBe("FT232R");
  });
});

// Le terminal local : la liste vient du cœur, et le formulaire n'envoie que
// l'identifiant du shell choisi dans cette liste.
describe("connexion directe : terminal local", () => {
  const SHELLS = [
    { id: "/bin/bash", nom: "bash", defaut: false },
    { id: "/usr/bin/zsh", nom: "zsh", defaut: true },
  ];
  const liste = () => document.getElementById("m-local-shell") as HTMLSelectElement;
  const aide = () => document.getElementById("m-local-hint") as HTMLElement;
  const ligne = (id: string) => document.getElementById(id) as HTMLElement;
  /** Coche un protocole. Le formulaire est remonté à chaque essai, après le
   *  câblage du module : c'est `manualOpen` qui le réaccorde ici. */
  const choisir = async (proto: string) => {
    document.querySelector<HTMLInputElement>(`input[name="proto"][value="${proto}"]`)!.checked = true;
    (await import("./connexion-directe")).manualOpen();
  };
  const repondre = (shells: unknown) =>
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "local_shells" ? shells : cmd === "serie_ports" ? [] : null));

  beforeEach(() => {
    invoke.mockReset();
    openLocal.mockReset();
    openLocal.mockResolvedValue(undefined);
    openManualSession.mockReset();
    monterDom();
  });

  const listes = () => invoke.mock.calls.filter((c) => c[0] === "local_shells");

  it("la fenêtre ouverte pour une connexion ne cherche pas les shells", async () => {
    // Sous Windows la liste interroge WSL : rien tant que « Local » n'est pas choisi.
    const { manualOpen } = await import("./connexion-directe");
    repondre(SHELLS);
    manualOpen();
    await vi.waitFor(() => expect(invoke.mock.calls.some((c) => c[0] === "serie_ports")).toBe(true));
    expect(listes()).toHaveLength(0);
    await choisir("serie");
    expect(listes()).toHaveLength(0);
    await choisir("local");
    await vi.waitFor(() => expect(liste().options).toHaveLength(2));
    expect(listes()).toHaveLength(1);
  });

  it("valider pendant la recherche attend la liste, puis ouvre le shell proposé", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    let rendre: (shells: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) =>
      cmd === "local_shells" ? new Promise((r) => (rendre = r)) : Promise.resolve(cmd === "serie_ports" ? [] : null));
    await choisir("local");
    expect(aide().textContent).toBe(t("local-recherche"));
    expect(liste().disabled).toBe(true);
    const validation = manualSubmit(new Event("submit"));
    await Promise.resolve();
    expect(openLocal).not.toHaveBeenCalled();
    expect(document.getElementById("m-error")!.hidden).toBe(true);
    rendre(SHELLS);
    await validation;
    expect(openLocal).toHaveBeenCalledWith({ id: "/usr/bin/zsh", nom: "zsh" });
  });

  it("fermer la fenêtre pendant la recherche abandonne la validation en attente", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    let rendre: (shells: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) =>
      cmd === "local_shells" ? new Promise((r) => (rendre = r)) : Promise.resolve(cmd === "serie_ports" ? [] : null));
    await choisir("local");
    const validation = manualSubmit(new Event("submit"));
    await Promise.resolve();
    // Échap : la fenêtre se ferme sans passer par le formulaire.
    document.getElementById("manual-modal")!.classList.remove("open");
    rendre(SHELLS);
    await validation;
    expect(openLocal).not.toHaveBeenCalled();
  });

  it("une recherche d'une ouverture précédente n'écrase pas le choix fait dans la nouvelle", async () => {
    const reponses: ((shells: unknown) => void)[] = [];
    invoke.mockImplementation((cmd: string) =>
      cmd === "local_shells" ? new Promise((r) => reponses.push(r)) : Promise.resolve(cmd === "serie_ports" ? [] : null));
    await choisir("local");
    await choisir("local");
    expect(reponses).toHaveLength(2);
    reponses[1](SHELLS);
    await vi.waitFor(() => expect(liste().options).toHaveLength(2));
    liste().value = "/bin/bash";
    reponses[0]([{ id: "/usr/bin/fish", nom: "fish", defaut: true }]);
    await Promise.resolve();
    await Promise.resolve();
    expect(liste().value).toBe("/bin/bash");
    expect([...liste().options].map((o) => o.value)).toEqual(["/bin/bash", "/usr/bin/zsh"]);
  });

  it("les shells du poste remplissent la liste, celui de l'utilisateur choisi d'avance", async () => {
    repondre(SHELLS);
    await choisir("local");
    await vi.waitFor(() => expect(aide().textContent).toBe(t("local-aide")));
    expect([...liste().options].map((o) => [o.value, o.textContent])).toEqual([["/bin/bash", "bash"], ["/usr/bin/zsh", "zsh"]]);
    expect(liste().value).toBe("/usr/bin/zsh");
    expect(liste().disabled).toBe(false);
  });

  it("choisir Local ne montre que le shell, et le bouton dit Ouvrir", async () => {
    const { manualOpen } = await import("./connexion-directe");
    repondre(SHELLS);
    manualOpen();
    const bouton = ligne("m-submit");
    expect(ligne("m-local-row").hidden).toBe(true);
    expect(bouton.textContent).toBe(t("se-connecter"));
    await choisir("local");
    expect(ligne("m-local-row").hidden).toBe(false);
    for (const champ of ["addr", "port", "user", "serie", "serie-vitesse", "key", "save", "alias", "password"]) {
      expect(ligne(`m-${champ}-row`).hidden, champ).toBe(true);
    }
    expect(ligne("m-auth-switch").hidden).toBe(true);
    expect((ligne("m-addr") as HTMLInputElement).required).toBe(false);
    expect(bouton.textContent).toBe(t("local-ouvrir"));
    // Le changement de langue relit cette clé : elle suit le protocole.
    expect(bouton.dataset.i18n).toBe("local-ouvrir");
    await choisir("serie");
    expect(ligne("m-local-row").hidden).toBe(true);
    expect(ligne("m-serie-row").hidden).toBe(false);
    expect(bouton.textContent).toBe(t("se-connecter"));
    await choisir("ssh");
    expect(ligne("m-addr-row").hidden).toBe(false);
    expect((ligne("m-addr") as HTMLInputElement).required).toBe(true);
    expect(bouton.dataset.i18n).toBe("se-connecter");
  });

  it("valider ouvre le shell choisi par son identifiant, sans rien joindre", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    repondre(SHELLS);
    await choisir("local");
    await vi.waitFor(() => expect(liste().options).toHaveLength(2));
    liste().value = "/bin/bash";
    await manualSubmit(new Event("submit"));
    expect(openLocal).toHaveBeenCalledTimes(1);
    expect(openLocal).toHaveBeenCalledWith({ id: "/bin/bash", nom: "bash" });
    expect(openManualSession).not.toHaveBeenCalled();
    expect(document.getElementById("manual-modal")!.classList.contains("open")).toBe(false);
  });

  it("un échec d'ouverture reste dans l'onglet : la soumission ne rejette pas", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    repondre(SHELLS);
    openLocal.mockRejectedValue(new Error("Le shell zsh n'a pas démarré"));
    await choisir("local");
    await vi.waitFor(() => expect(liste().options).toHaveLength(2));
    await expect(manualSubmit(new Event("submit"))).resolves.toBeUndefined();
    expect(openLocal).toHaveBeenCalledWith({ id: "/usr/bin/zsh", nom: "zsh" });
  });

  it("sans shell accessible, la liste est grisée et valider le dit sans rien ouvrir", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    repondre([]);
    await choisir("local");
    await vi.waitFor(() => expect(aide().textContent).toBe(t("local-aucun-shell")));
    expect(liste().disabled).toBe(true);
    await manualSubmit(new Event("submit"));
    expect(openLocal).not.toHaveBeenCalled();
    const erreur = document.getElementById("m-error")!;
    expect(erreur.hidden).toBe(false);
    expect(erreur.textContent).toBe(t("local-aucun-shell"));
    expect(document.getElementById("manual-modal")!.classList.contains("open")).toBe(true);
  });

  it("une liste qui échoue se dit, et vide ce qu'une ouverture précédente avait proposé", async () => {
    repondre(SHELLS);
    await choisir("local");
    await vi.waitFor(() => expect(liste().options).toHaveLength(2));
    invoke.mockImplementation((cmd: string) =>
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
      cmd === "local_shells" ? Promise.reject("tâche interrompue") : Promise.resolve(cmd === "serie_ports" ? [] : null),
    );
    await choisir("local");
    await vi.waitFor(() => expect(aide().textContent).toBe(t("local-liste-impossible", { e: "tâche interrompue" })));
    expect(liste().options).toHaveLength(0);
    expect(liste().disabled).toBe(true);
  });
});

describe("connexion directe : pas d'identifiant dans l'adresse", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    monterDom();
  });

  // « alice:motdepasse@srv » saisi dans l'adresse serait retenu par la mémoire
  // des onglets : l'adresse refuse « @ » et les espaces, l'utilisateur « : »,
  // avant toute connexion.
  for (const proto of ["ssh", "rdp", "vnc"]) {
    it(`refuse un « @ » dans l'adresse en ${proto}`, async () => {
      const { manualSubmit } = await import("./connexion-directe");
      (document.querySelector(`input[name="proto"][value="${proto}"]`) as HTMLInputElement).checked = true;
      (document.getElementById("m-addr") as HTMLInputElement).value = "alice:motdepasse@srv";
      (document.getElementById("m-user") as HTMLInputElement).value = "alice";
      await manualSubmit(new Event("submit"));
      const erreur = document.getElementById("m-error") as HTMLElement;
      expect(erreur.hidden).toBe(false);
      expect(erreur.textContent).toBe(t("cd-adresse-sans-identifiant"));
      expect(openManualSession).not.toHaveBeenCalled();
      expect(invoke).not.toHaveBeenCalled();
    });
  }

  it("refuse un « : » dans l'utilisateur et un espace dans l'adresse", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    (document.getElementById("m-addr") as HTMLInputElement).value = "srv";
    (document.getElementById("m-user") as HTMLInputElement).value = "alice:motdepasse";
    await manualSubmit(new Event("submit"));
    expect(document.getElementById("m-error")!.textContent).toBe(t("cd-utilisateur-sans-deux-points"));
    (document.getElementById("m-addr") as HTMLInputElement).value = "srv motdepasse";
    (document.getElementById("m-user") as HTMLInputElement).value = "alice";
    await manualSubmit(new Event("submit"));
    expect(document.getElementById("m-error")!.textContent).toBe(t("cd-adresse-sans-identifiant"));
    expect(openManualSession).not.toHaveBeenCalled();
  });
});

describe("connexion directe : hôte local « doom »", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    openDoom.mockReset();
    openDoom.mockResolvedValue(undefined);
    monterDom();
  });

  const remplir = (addr: string, port = "") => {
    (document.getElementById("m-addr") as HTMLInputElement).value = addr;
    (document.getElementById("m-port") as HTMLInputElement).value = port;
    (document.getElementById("m-user") as HTMLInputElement).value = "marine";
  };

  it("sans port, ouvre l'onglet local et ne se connecte nulle part", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    remplir("Doom");
    await manualSubmit(new Event("submit"));
    expect(openDoom).toHaveBeenCalledTimes(1);
    expect(openManualSession).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("avec un port, vise une vraie machine de ce nom", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockResolvedValue(undefined);
    remplir("doom", "22");
    await manualSubmit(new Event("submit"));
    expect(openDoom).not.toHaveBeenCalled();
    expect(openManualSession).toHaveBeenCalledTimes(1);
  });

  it("ne prend pas un nom voisin pour lui", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockResolvedValue(undefined);
    remplir("doom.example.org");
    await manualSubmit(new Event("submit"));
    expect(openDoom).not.toHaveBeenCalled();
    expect(openManualSession).toHaveBeenCalledTimes(1);
  });
});

// Utilisateur ou mot de passe manquant : il se demande dans la boîte
// d'identifiants, champ utilisateur vide (Avash ne devine jamais le compte),
// RDP compris.
describe("connexion directe : identifiants manquants demandés", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    askPassword.mockReset();
    openRdp.mockReset();
    monterDom();
  });

  const choisir = (proto: string) => {
    (document.querySelector(`input[name="proto"][value="${proto}"]`) as HTMLInputElement).checked = true;
  };
  const saisir = (id: string, valeur: string) => {
    (document.getElementById(id) as HTMLInputElement).value = valeur;
  };

  it("SSH sans utilisateur : le demande seul, puis se connecte sous ce compte", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    saisir("m-addr", "10.0.0.7");
    askPassword.mockResolvedValue({ user: "root", password: "", remember: false });
    await manualSubmit(new Event("submit"));
    expect(askPassword).toHaveBeenCalledTimes(1);
    expect(askPassword.mock.calls[0][0]).toBe("10.0.0.7:22");
    expect(askPassword.mock.calls[0][3]).toEqual({ utilisateur: "seul" });
    expect(openManualSession).toHaveBeenCalledTimes(1);
    expect(openManualSession.mock.calls[0][0]).toMatchObject({ addr: "10.0.0.7", user: "root" });
  });

  it("SSH sans utilisateur, demande annulée : aucune connexion, le formulaire reste", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    saisir("m-addr", "10.0.0.7");
    askPassword.mockResolvedValue(null);
    await manualSubmit(new Event("submit"));
    expect(openManualSession).not.toHaveBeenCalled();
    expect(document.getElementById("m-error")!.hidden).toBe(true);
  });

  it("SSH : un « : » dans l'utilisateur de la boîte est refusé et redemandé", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    saisir("m-addr", "10.0.0.7");
    askPassword
      .mockResolvedValueOnce({ user: "alice:secret", password: "", remember: false })
      .mockResolvedValueOnce({ user: "alice", password: "", remember: false });
    await manualSubmit(new Event("submit"));
    expect(askPassword).toHaveBeenCalledTimes(2);
    expect(askPassword.mock.calls[1][1]).toBe(t("cd-utilisateur-sans-deux-points"));
    expect(openManualSession.mock.calls[0][0]).toMatchObject({ user: "alice" });
  });

  it("RDP sans mot de passe ni trousseau : le demande au lieu d'échouer", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    saisir("m-user", "DOMAINE\\alice");
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_password_known" ? false : undefined));
    askPassword.mockResolvedValue({ password: MDP, remember: false });
    await manualSubmit(new Event("submit"));
    expect(askPassword).toHaveBeenCalledTimes(1);
    expect(askPassword.mock.calls[0][0]).toContain("10.0.0.9:3389");
    expect(openRdp).toHaveBeenCalledTimes(1);
    expect(openRdp.mock.calls[0][0]).toMatchObject({ host: "10.0.0.9", port: 3389, user: "DOMAINE\\alice", password: MDP });
    expect(invoke).not.toHaveBeenCalledWith("rdp_password_save", expect.anything());
  });

  it("RDP sans mot de passe mais connu du trousseau : rien n'est demandé", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    saisir("m-user", "alice");
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_password_known" ? true : undefined));
    await manualSubmit(new Event("submit"));
    expect(askPassword).not.toHaveBeenCalled();
    expect(openRdp.mock.calls[0][0]).toMatchObject({ user: "alice", password: "" });
  });

  it("RDP sans utilisateur : utilisateur et mot de passe demandés ensemble, mémorisés si coché", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    saisir("m-port", "3390");
    invoke.mockResolvedValue(undefined);
    askPassword.mockResolvedValue({ user: "alice", password: MDP, remember: true });
    await manualSubmit(new Event("submit"));
    expect(askPassword.mock.calls[0][0]).toBe("10.0.0.9:3390");
    expect(askPassword.mock.calls[0][3]).toEqual({ utilisateur: "avec" });
    // Mémorisé par l'onglet une fois la session ouverte, pas avant.
    expect(invoke).not.toHaveBeenCalledWith("rdp_password_save", expect.anything());
    expect(openRdp.mock.calls[0][0]).toMatchObject({ user: "alice", password: MDP, memoriser: true });
  });

  it("RDP, demande annulée : aucune connexion ni enregistrement", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    askPassword.mockResolvedValue(null);
    await manualSubmit(new Event("submit"));
    expect(openRdp).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("RDP : la boîte d'identifiants ne s'empile pas sur la connexion directe, qui revient intacte si on annule", async () => {
    // Une seule boîte visible à la fois.
    const { manualSubmit } = await import("./connexion-directe");
    document.getElementById("manual-modal")!.classList.add("open");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    let ouverteDessous: boolean | null = null;
    askPassword.mockImplementation(() => {
      ouverteDessous = document.getElementById("manual-modal")!.classList.contains("open");
      return Promise.resolve(null);
    });
    await manualSubmit(new Event("submit"));
    expect(ouverteDessous).toBe(false);
    expect(document.getElementById("manual-modal")!.classList.contains("open")).toBe(true);
    expect((document.getElementById("m-addr") as HTMLInputElement).value).toBe("10.0.0.9");
    expect(openRdp).not.toHaveBeenCalled();
    // Le focus revient dans le formulaire, pas sur le bouton caché derrière.
    expect(document.activeElement?.id).toBe("m-submit");
  });

  it("RDP, mot de passe connu du trousseau : la connexion directe ne clignote pas", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    const modale = document.getElementById("manual-modal")!;
    modale.classList.add("open");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    saisir("m-user", "alice");
    const etats: boolean[] = [];
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_known") { etats.push(modale.classList.contains("open")); return Promise.resolve(true); }
      return Promise.resolve(undefined);
    });
    await manualSubmit(new Event("submit"));
    expect(etats).toEqual([true]);
    expect(askPassword).not.toHaveBeenCalled();
  });

  it("RDP : l'utilisateur saisi dans la boîte reste dans le formulaire si l'enregistrement échoue", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    choisir("rdp");
    saisir("m-addr", "10.0.0.9");
    (document.getElementById("m-rdp-save") as HTMLInputElement).checked = true;
    saisir("m-rdp-name", "bureau");
    askPassword.mockResolvedValue({ user: "alice", password: MDP, remember: false });
    invoke.mockImplementation((cmd: string) =>
      cmd === "rdp_host_save" ? Promise.reject(new Error("nom déjà pris")) : Promise.resolve(undefined));
    await manualSubmit(new Event("submit"));
    expect(openRdp).not.toHaveBeenCalled();
    expect((document.getElementById("m-user") as HTMLInputElement).value).toBe("alice");
  });

  it("VNC sans utilisateur ni mot de passe : part tel quel, sans boîte", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    choisir("vnc");
    saisir("m-addr", "10.0.0.9");
    await manualSubmit(new Event("submit"));
    expect(askPassword).not.toHaveBeenCalled();
    expect(openRdp.mock.calls[0][0]).toMatchObject({ host: "10.0.0.9", port: 5900, vnc: true });
  });
});

describe("connexion directe : Échap pendant la connexion", () => {
  beforeEach(() => {
    invoke.mockReset();
    openManualSession.mockReset();
    closeSession.mockReset();
    monterDom();
    document.getElementById("manual-modal")!.classList.add("open");
  });

  /** Une connexion qui attend le serveur, annulée par la fermeture de son onglet. */
  function connexionEnAttente() {
    openManualSession.mockImplementation((_cible: unknown, _alias: unknown, surOnglet?: (id: number) => void) =>
      new Promise((_r, rejeter) => {
        surOnglet?.(7);
        closeSession.mockImplementation(() => rejeter(new Error("[AVASH_ANNULE] Connexion annulée.")));
      }));
  }

  it("Échap annule la connexion en cours et rend le formulaire, saisie intacte", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    connexionEnAttente();
    const envoi = soumettre(manualSubmit);
    await vi.waitFor(() => expect(openManualSession).toHaveBeenCalledTimes(1));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(closeSession).toHaveBeenCalledWith(7);
    await envoi;
    expect(document.getElementById("manual-modal")!.classList.contains("open")).toBe(true);
    expect((document.getElementById("m-addr") as HTMLInputElement).value).toBe("10.0.0.7");
    expect(document.getElementById("m-error")!.hidden).toBe(true);
    expect((document.getElementById("m-submit") as HTMLButtonElement).disabled).toBe(false);
  });

  it("hors connexion, Échap ferme la boîte", async () => {
    await import("./connexion-directe");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(document.getElementById("manual-modal")!.classList.contains("open")).toBe(false);
  });
});

describe("connexion directe : une soumission à la fois", () => {
  beforeEach(() => {
    invoke.mockReset();
    askPassword.mockReset();
    openRdp.mockReset();
    monterDom();
  });

  it("deux Entrée rapprochées en RDP ne lancent qu'un parcours", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    (document.querySelector('input[name="proto"][value="rdp"]') as HTMLInputElement).checked = true;
    (document.getElementById("m-addr") as HTMLInputElement).value = "10.0.0.9";
    let repondre: (v: unknown) => void = () => {};
    askPassword.mockImplementation(() => new Promise((r) => (repondre = r)));
    invoke.mockResolvedValue(false);
    const a = manualSubmit(new Event("submit"));
    const b = manualSubmit(new Event("submit"));
    await vi.waitFor(() => expect(askPassword).toHaveBeenCalledTimes(1));
    await b;
    repondre({ user: "alice", password: MDP, remember: false });
    await a;
    expect(askPassword).toHaveBeenCalledTimes(1);
    expect(openRdp).toHaveBeenCalledTimes(1);
  });
});

// En dernier : chaque import neuf laisse ses écouteurs sur la fenêtre.
// Le nom n'est que proposé d'après l'adresse : un onglet qui porterait celui d'une
// autre machine en prendrait le dossier, la protection et l'exception de journal.
describe("connexion directe : le nom de l'onglet est celui du serveur joint", () => {
  beforeEach(() => {
    vi.resetModules(); // les écouteurs se posent sur le DOM à l'import
    invoke.mockReset();
    openManualSession.mockReset();
    monterDom();
  });
  const champ = (id: string) => document.getElementById(id) as HTMLInputElement;
  const taper = (adresse: string) => {
    champ("m-addr").value = adresse;
    champ("m-addr").dispatchEvent(new Event("blur"));
  };

  it("sans enregistrer, un nom proposé puis dépassé ne sert pas", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    openManualSession.mockResolvedValue(undefined);
    champ("m-user").value = "root";
    taper("10.0.0.5");
    champ("m-addr").value = "10.0.0.6";
    await manualSubmit(new Event("submit"));
    expect(openManualSession).toHaveBeenCalledWith(expect.objectContaining({ addr: "10.0.0.6" }), undefined, expect.any(Function));
  });

  it("le nom proposé suit l'adresse, jamais un nom écrit à la main", async () => {
    await import("./connexion-directe");
    taper("10.0.0.5");
    taper("10.0.0.6");
    expect(champ("m-alias").value).toBe("10.0.0.6");
    champ("m-alias").value = "prod";
    taper("10.0.0.7");
    expect(champ("m-alias").value).toBe("prod");
  });

  it("Entrée dans l'adresse corrigée enregistre le nom qui va avec", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    invoke.mockResolvedValue({ alertes: [] });
    openManualSession.mockResolvedValue(undefined);
    champ("m-user").value = "root";
    champ("m-save").checked = true;
    taper("10.0.0.5");
    // Validé sans quitter le champ.
    champ("m-addr").value = "10.0.0.6";
    await manualSubmit(new Event("submit"));
    expect(invoke).toHaveBeenCalledWith("host_save", expect.objectContaining({ alias: "10.0.0.6", addr: "10.0.0.6" }));
  });

  it("après un enregistrement, une autre adresse ne prend pas le nom enregistré", async () => {
    const { manualSubmit } = await import("./connexion-directe");
    invoke.mockResolvedValue({ alertes: [] });
    openManualSession.mockRejectedValueOnce(new Error("refusée")).mockResolvedValueOnce(undefined);
    champ("m-user").value = "root";
    champ("m-save").checked = true;
    champ("m-alias").value = "prod";
    taper("10.0.0.7");
    await manualSubmit(new Event("submit"));
    expect(openManualSession).toHaveBeenLastCalledWith(expect.anything(), "prod", expect.any(Function));
    taper("10.0.0.8");
    await manualSubmit(new Event("submit"));
    expect(openManualSession).toHaveBeenLastCalledWith(expect.anything(), undefined, expect.any(Function));
  });
});
