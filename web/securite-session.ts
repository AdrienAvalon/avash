// Barre d'état de sécurité d'une session SSH, et d'un bureau VNC ouvert sans
// chiffrement.
//
// Le premier contact (clé apprise sans comparaison à une référence) est le
// moment le plus fragile d'une connexion et ne doit pas passer pour une
// reconnexion à un hôte connu. La barre montre ce que la poignée de main a
// établi, et rien d'autre : chaque champ vient du cœur (`session_securite`),
// aucun n'est déduit de la configuration.
import { sansHoteDistant, state, type Session } from "./etat";
import { t, tTexte } from "./i18n";

/** Reflet de `avash::ssh::SecuriteSession` (noms des champs compris). */
export type SecuriteSession = {
  cle_hote: "connue" | "premier-contact" | null;
  algorithme_cle_hote: string;
  empreinte_cle_hote: string;
  echange_de_cles: string;
  chiffrement: string;
  integrite: string | null;
  authentification: "cle" | "agent" | "mot-de-passe" | "clavier-interactif" | "aucune" | null;
  /** Rebonds (`ProxyJump`) dont la clé vient d'être apprise, `hôte:port`. */
  rebonds_premier_contact?: string[];
  /** Le mot de passe mémorisé a été refusé, et une clé a ouvert la session. */
  mot_de_passe_perime?: boolean;
};

/** Le bouclier de la barre, construit nœud par nœud : aucun HTML n'est
 *  interprété dans ce module, pas même une constante. */
function bouclier(): SVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "2");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  const trait = document.createElementNS(NS, "path");
  trait.setAttribute("d", "M12 3 19 6v6c0 5-3 8-7 9-4-1-7-4-7-9V6Z");
  svg.append(trait);
  return svg;
}

/** Bureaux VNC dont la session est ouverte sans chiffrement, par id
 *  d'onglet. Dit par le processus de bureau distant (trame [26]), jamais
 *  déduit de la fiche ; retiré dès que la session n'est plus en direct. */
const bureauxEnClair = new Set<number>();

/** Note qu'un bureau est (ou n'est plus) en session VNC non chiffrée. La
 *  barre suit au prochain `majBarreSecurite`. */
export function noterBureauEnClair(id: number, enClair: boolean): void {
  if (enClair) bureauxEnClair.add(id);
  else bureauxEnClair.delete(id);
}

/** La barre d'un bureau VNC non chiffré : ce qui circule en clair, et la
 *  voie recommandée. Elle reste tant que la session vit. */
export function rendreBarreVncClair(barre: HTMLElement): void {
  barre.hidden = false;
  barre.classList.remove("premier-contact", "deplie");
  barre.classList.add("non-chiffre");
  const verdict = morceau("bs-cle", t("vnc-clair-barre"), t("vnc-clair-marque"));
  verdict.prepend(bouclier());
  barre.replaceChildren(verdict, morceau("bs-detail", t("vnc-clair-barre-detail"), t("vnc-clair-barre-detail")));
}

/** Barre dépliée : un choix de l'utilisateur, gardé d'un onglet à l'autre. */
let depliee = false;

/** « Détails » : déplie la barre sur plusieurs lignes, textes entiers.
 *  Empreinte, échange de clés et chiffrement se tronquent, et l'infobulle
 *  n'existe ni au clavier ni au toucher. */
function boutonDeplier(barre: HTMLElement): HTMLButtonElement {
  const bouton = document.createElement("button");
  bouton.type = "button";
  bouton.className = "btn-ghost bs-deplier";
  bouton.textContent = t(depliee ? "securite-replier" : "securite-details");
  bouton.setAttribute("aria-expanded", String(depliee));
  bouton.addEventListener("click", () => {
    depliee = !depliee;
    barre.classList.toggle("deplie", depliee);
    bouton.textContent = t(depliee ? "securite-replier" : "securite-details");
    bouton.setAttribute("aria-expanded", String(depliee));
    // La barre change de hauteur : le terminal se réajuste à la place restante.
    window.dispatchEvent(new Event("resize"));
  });
  return bouton;
}

function morceau(classe: string, texte: string, titre?: string): HTMLElement {
  const el = document.createElement("span");
  el.className = classe;
  // `textContent`, jamais `innerHTML` : l'empreinte et les noms d'algorithmes
  // viennent de l'échange avec le serveur.
  el.textContent = texte;
  if (titre) el.title = titre;
  return el;
}

/**
 * Remplit la barre pour la session donnée, ou la masque quand il n'y a pas de
 * session SSH à décrire (accueil, bureau distant, console série).
 *
 * La barre reste affichée pendant toute la vie de l'onglet, connexion en cours
 * et session terminée comprises : la faire apparaître à la connexion changerait
 * la hauteur du terminal juste après l'ouverture du shell, donc sa taille en
 * lignes, sous les yeux de l'utilisateur.
 */
export function rendreBarreSecurite(barre: HTMLElement, s: Session | null): void {
  barre.classList.remove("non-chiffre", "cle-connue");
  if (!s || sansHoteDistant(s)) {
    barre.hidden = true;
    barre.replaceChildren();
    return;
  }
  barre.hidden = false;
  barre.classList.remove("premier-contact", "deplie");
  const e = s.securite;
  if (s.etat !== "live" || !e) {
    const texte = s.etat === "closed" ? t(s.coupee ? "session-coupee" : "session-terminee") : s.etat === "live" ? t("session-connectee") : t("session-connexion-en-cours");
    barre.replaceChildren(morceau("bs-etat", texte));
    return;
  }

  const enfants: HTMLElement[] = [];
  // Quatre cas, du plus inquiétant au plus rassurant. « Clé connue » ne
  // s'affiche que si le cœur l'a dit en toutes lettres : un état absent ne
  // passe pas pour connu.
  const rebonds = e.rebonds_premier_contact ?? [];
  const premier = e.cle_hote === "premier-contact";
  let libelle: string;
  let aide: string;
  if (premier) {
    libelle = t("securite-premier-contact");
    aide = t("securite-premier-contact-aide");
  } else if (rebonds.length > 0) {
    // La cible est connue, mais un maillon du trajet vient d'être appris : c'est
    // lui qui a pu être intercepté, et il a déjà reçu ses identifiants.
    libelle = tTexte("securite-rebond-premier-contact", { rebonds: rebonds.join(", ") });
    aide = t("securite-rebond-premier-contact-aide");
  } else if (e.cle_hote === "connue") {
    libelle = t("securite-cle-connue");
    aide = t("securite-cle-connue-aide");
  } else {
    libelle = t("securite-cle-indeterminee");
    aide = t("securite-cle-indeterminee-aide");
  }
  barre.classList.toggle("premier-contact", premier || rebonds.length > 0);
  // Le chemin, en tête, le dit déjà : l'habillage Console peut l'y laisser.
  barre.classList.toggle("cle-connue", libelle === t("securite-cle-connue"));
  const cle = morceau("bs-cle", libelle, aide);
  cle.prepend(bouclier());
  enfants.push(cle);
  if (e.empreinte_cle_hote) {
    // L'empreinte est le premier morceau à se raccourcir quand la fenêtre est
    // étroite : son infobulle la donne en entier, c'est elle qu'on compare.
    const complete = `${e.algorithme_cle_hote} ${e.empreinte_cle_hote}`.trim();
    enfants.push(morceau("bs-mono bs-empreinte", complete, `${t("securite-empreinte")}\n${complete}`));
  }
  if (e.echange_de_cles) enfants.push(morceau("bs-mono", e.echange_de_cles, t("securite-echange")));
  if (e.chiffrement) enfants.push(morceau("bs-mono", e.chiffrement, t("securite-chiffrement")));
  if (e.integrite) enfants.push(morceau("bs-mono bs-mac", e.integrite, t("securite-integrite")));
  if (e.authentification) enfants.push(morceau("bs-auth", t(`securite-auth-${e.authentification}`)));
  enfants.push(boutonDeplier(barre));
  barre.classList.toggle("deplie", depliee);
  barre.replaceChildren(...enfants);
}

/** Met la barre à jour pour l'onglet actif. Appelée à chaque changement
 *  d'onglet ou d'état de session (par `setTitlebar`, qui les voit tous). */
export function majBarreSecurite(): void {
  const barre = document.getElementById("barre-securite");
  if (!barre) return;
  if (state.active !== null && bureauxEnClair.has(state.active)) {
    rendreBarreVncClair(barre);
    return;
  }
  const s = state.active === null ? null : (state.sessions.get(state.active) ?? null);
  rendreBarreSecurite(barre, s);
}
