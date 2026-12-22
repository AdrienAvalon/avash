// Le chemin de la session active, en tête : du poste à la cible, rebond par
// rebond, avec ce que la poignée de main a établi pour chacun. Rien n'est
// déduit de la configuration hors le nom des rebonds.

import { $, state } from "./etat";
import { libelleSur } from "./filters";
import { t } from "./i18n";
import { teinteDossier } from "./teinte-dossier";

const morceau = (classe: string, texte: string): HTMLElement => {
  const el = document.createElement("span");
  el.className = classe;
  el.textContent = texte;
  return el;
};

/** Le nom d'un maillon de `ProxyJump` (`ada@porte:2222` → `porte`). */
export function nomRebond(maillon: string): string {
  const sansUser = maillon.trim().replace(/^[^@]*@/, "");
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

export function rendreChemin(): void {
  const zone = $("chemin");
  const s = state.active === null ? undefined : state.sessions.get(state.active);
  if (!s || s.serie || s.closed) {
    zone.replaceChildren();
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

  const enfants: HTMLElement[] = [morceau("maillon", t("chemin-poste"))];
  for (const maillon of (h?.proxy_jump ?? "").split(",").map((m) => m.trim()).filter((m) => m && m.toLowerCase() !== "none")) {
    const nom = nomRebond(maillon);
    enfants.push(fleche(), morceau("maillon fort", libelleSur(nom)));
    if (e) enfants.push(badge(vientDEtreAppris(nom, appris)));
  }
  enfants.push(fleche(), morceau("maillon fort", libelleSur(s.alias)));
  if (e?.cle_hote === "connue" || e?.cle_hote === "premier-contact") enfants.push(badge(e.cle_hote === "premier-contact"));
  else if (s.etat === "connecting") enfants.push(morceau("badge a-verifier", `[${t("chemin-en-cours")}]`));
  const dossier = h?.folder.split("/")[0];
  if (dossier) enfants.push(morceau(`dossier ${teinteDossier(dossier)}`, dossier));
  zone.replaceChildren(...enfants);
}
