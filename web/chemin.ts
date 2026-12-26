// Le chemin de la session active, en tête : du poste à la cible, rebond par
// rebond, avec ce que la poignée de main a établi pour chacun. Rien n'est
// déduit de la configuration hors le nom des rebonds.

import { $, sansHoteDistant, state } from "./etat";
import { libelleSur } from "./filters";
import { t } from "./i18n";
import { dossierProtege, dossierSession } from "./protection";
import { teinteDossier } from "./teinte-dossier";

const morceau = (classe: string, texte: string): HTMLElement => {
  const el = document.createElement("span");
  el.className = classe;
  el.textContent = texte;
  return el;
};

/** Le nom d'un maillon de `ProxyJump` (`ada@porte:2222` → `porte`). */
export function nomRebond(maillon: string): string {
  const sansUser = maillon.trim().replace(/^.*@/, "");
  const crochets = /^\[([^\]]+)\]/.exec(sansUser);
  if (crochets) return crochets[1];
  return sansUser.split(":").length === 2 ? sansUser.split(":")[0] : sansUser;
}

/** Un rebond dont la clé vient d'être apprise : le cœur les nomme `hôte:port`,
 *  adresse résolue ou alias selon la configuration. */
const vientDEtreAppris = (nom: string, appris: readonly string[]): boolean => {
  const h = state.hosts.find((x) => x.alias === nom);
  const noms = [nom, h?.hostname ?? nom].map((n) => n.toLowerCase());
  return appris.some((a) => noms.some((n) => a.toLowerCase().startsWith(`${n}:`)));
};

/** Le dossier en pastille, suivi du mot « protégé » quand il l'est. */
const etiquettes = (dossier: string): HTMLElement[] => {
  const racine = dossier.split("/")[0];
  if (!racine) return [];
  const pastille = morceau(`dossier ${teinteDossier(racine)}`, racine);
  return dossierProtege(dossier) ? [pastille, morceau("protege", t("dossier-protege"))] : [pastille];
};

/** `bureau` : le dossier du bureau distant actif, s'il est protégé. Un bureau
 *  n'a pas de chemin à montrer, seulement cette mise en garde. */
export function rendreChemin(bureau: string | null = null): void {
  const zone = $("chemin");
  const s = state.active === null ? undefined : state.sessions.get(state.active);
  if (!s || sansHoteDistant(s) || s.closed) {
    zone.replaceChildren(...(bureau === null ? [] : etiquettes(bureau)));
    return;
  }
  const h = state.hosts.find((x) => x.alias === s.alias);
  const e = s.securite;
  const appris = e?.rebonds_premier_contact ?? [];
  const fleche = () => {
    const f = morceau("fleche", "──>");
    f.setAttribute("aria-hidden", "true");
    return f;
  };
  const badge = (premier: boolean) =>
    morceau(premier ? "badge a-verifier" : "badge connu", `[${t(premier ? "chemin-premier" : "chemin-connue")}]`);

  const enfants: HTMLElement[] = [morceau("maillon depart", t("chemin-poste"))];
  for (const maillon of (h?.proxy_jump ?? "").split(",").map((m) => m.trim()).filter((m) => m && m.toLowerCase() !== "none")) {
    const nom = nomRebond(maillon);
    const vers = fleche();
    vers.classList.add("vers-rebond");
    enfants.push(vers, morceau("maillon fort rebond", libelleSur(nom)));
    if (e) {
      const mention = badge(vientDEtreAppris(nom, appris));
      mention.classList.add("rebond");
      enfants.push(mention);
    }
  }
  if (enfants.length > 1) enfants[1].classList.add("depart");
  enfants.push(fleche(), morceau("maillon fort cible", libelleSur(s.alias)));
  if (e?.cle_hote === "connue" || e?.cle_hote === "premier-contact") enfants.push(badge(e.cle_hote === "premier-contact"));
  else if (s.etat === "connecting") enfants.push(morceau("badge a-verifier", `[${t("chemin-en-cours")}]`));
  zone.replaceChildren(...enfants, ...etiquettes(dossierSession(s)));
}
