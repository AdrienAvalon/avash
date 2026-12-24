// File des transferts SFTP : états et décisions, sans DOM.
//
// Les décisions (qui part, comment une issue se classe, ce que la ligne
// affiche, quand le bouton « Annuler » a un sens) sont ici, testées sans
// document ; sftp.ts ne garde que le câblage et le rendu de chaque ligne.

import { humanSize } from "./filters";
import { messageSftp } from "./erreurs-connexion";
import { langue, pluriel, t, tTexte, type Langue } from "./i18n";
import { messageCoeur } from "./messages-coeur";

export type EtatTransfert = "attente" | "en-cours" | "fini" | "erreur" | "annule";
export type SorteTransfert = "download" | "upload" | "copie";

export type Transfert<S = unknown> = {
  id: number;
  kind: SorteTransfert;
  nom: string;
  fichier: string;
  fait: number;
  total: number;
  termines: number;
  nombre: number;
  etat: EtatTransfert;
  vitesse: number;
  message: string;
  lancer: () => Promise<string>;
  /** Pour la vitesse : dernier point mesuré. */
  dernierT: number;
  dernierFait: number;
  /** Session d'origine, pour rafraîchir sa liste à la fin. */
  session: S;
  /** Copie directe (scp menée par l'hôte source) : le cœur n'émet aucune
   *  progression pour elle, la ligne ne doit pas dire « 0 o ». */
  direct: boolean;
};

/** Événement `sftp-progress` du cœur, rapporté à sa ligne par `transfert`. */
export type Progression = { transfert: number; fichier: string; done: number; total: number; termines: number; nombre: number };

/** Transferts menés de front sur une même session ; les suivants de cette
 *  session attendent leur tour.
 *
 *  Par session : trois transferts lents vers un serveur ne bloquent pas un
 *  onglet vers un autre. Elle borne aussi ce qu'une connexion SSH porte à la
 *  fois, en plus du budget d'octets en vol que le cœur tient par session. */
export const PARALLELE = 3;

/** Transferts menés de front, toutes sessions confondues : la borne du disque
 *  et du lien réseau du poste, que plusieurs onglets partagent. */
export const PARALLELE_TOTAL = 6;

/** Un transfert neuf, en attente. */
export function nouveauTransfert<S>(
  id: number, kind: SorteTransfert, nom: string, session: S, lancer: (id: number) => Promise<string>, direct = false,
): Transfert<S> {
  return {
    id, kind, nom, fichier: "", fait: 0, total: 0, termines: 0, nombre: 1,
    etat: "attente", vitesse: 0, message: "", lancer: () => lancer(id),
    dernierT: 0, dernierFait: 0, session, direct,
  };
}

/** Les transferts en attente qui peuvent partir maintenant, dans l'ordre de la
 *  file, sans dépasser `parSession` transferts en cours sur leur session ni
 *  `total` en tout. Une session pleine ne retient pas ceux des autres. */
export function aLancer<T extends Pick<Transfert, "etat" | "session">>(
  file: readonly T[], parSession = PARALLELE, total = PARALLELE_TOTAL,
): T[] {
  const enCoursPar = new Map<unknown, number>();
  let enCours = 0;
  for (const x of file) {
    if (x.etat !== "en-cours") continue;
    enCours++;
    enCoursPar.set(x.session, (enCoursPar.get(x.session) ?? 0) + 1);
  }
  const partants: T[] = [];
  for (const x of file) {
    if (enCours >= total) break;
    if (x.etat !== "attente") continue;
    const n = enCoursPar.get(x.session) ?? 0;
    if (n >= parSession) continue;
    partants.push(x);
    enCours++;
    enCoursPar.set(x.session, n + 1);
  }
  return partants;
}

/** Classe l'issue d'un transfert. Le cœur dit « Transfert annulé » quand
 *  l'annulation a pris : la ligne passe « annulé » (reprise possible), pas
 *  « erreur ». Un succès remplit la barre même si aucun événement de
 *  progression n'est arrivé (copie directe, fichier vide). */
export function conclure(x: Transfert, issue: { ok: true; message: string } | { ok: false; erreur: string }): void {
  if (issue.ok) {
    x.etat = "fini";
    x.message = issue.message;
    x.fait = x.total || x.fait;
  } else {
    x.etat = issue.erreur.includes("Transfert annulé") ? "annule" : "erreur";
    x.message = x.etat === "erreur" ? messageSftp(issue.erreur) : issue.erreur;
  }
}

/** Reporte un événement de progression sur son transfert. La vitesse est une
 *  moyenne mobile recalculée au plus toutes les demi-secondes, pour que le
 *  chiffre ne tremble pas à la cadence des événements (80 ms). */
export function appliquerProgression(x: Transfert, p: Progression, maintenant: number): void {
  const dt = (maintenant - x.dernierT) / 1000;
  if (dt >= 0.5) {
    const instant = (p.done - x.dernierFait) / dt;
    x.vitesse = x.vitesse > 0 ? x.vitesse * 0.6 + instant * 0.4 : instant;
    x.dernierT = maintenant;
    x.dernierFait = p.done;
  }
  x.fichier = p.nombre > 1 ? p.fichier : "";
  x.fait = p.done;
  x.total = p.total;
  x.termines = p.termines;
  x.nombre = p.nombre;
}

/** Largeur de la barre, en pour cent. */
export function pourcentage(x: Pick<Transfert, "etat" | "fait" | "total">): number {
  if (x.etat === "fini") return 100;
  return x.total ? Math.round((x.fait / x.total) * 100) : 0;
}

/** Un dossier arrivé avec des éléments en moins : le cœur les compte après un
 *  « ; » (« … ; 3 lien(s)… »). Un nom transcrit pour Windows, lui, est arrivé. La ligne reste alors jusqu'au clic. */
export function incomplet(x: Pick<Transfert, "etat" | "message" | "nombre">): boolean {
  return x.etat === "fini" && / ; \d+ (?!nom\(s\) transcrit|fichier\(s\) provisoire)/.test(x.message);
}

/** Le texte de détail d'une ligne, dans la langue courante. */
export function detailTransfert(x: Transfert): string {
  if (x.etat === "en-cours" && x.direct && x.kind === "copie") {
    // Copie directe : aucun événement de progression (scp chez la source),
    // « 0 o » ferait croire à un transfert figé : on dit ce qui se passe.
    return t("sftp-copie-directe-en-cours");
  }
  if (x.etat === "en-cours") {
    const l = langue();
    const vit = x.vitesse > 0 ? ` · ${humanSize(Math.round(x.vitesse), l)}/s` : "";
    return x.nombre > 1
      ? `${tTexte("sftp-elements-faits", { fait: humanSize(x.fait, l), total: humanSize(x.total, l), termines: x.termines, nombre: x.nombre })}${vit}${x.fichier ? ` · ${x.fichier}` : ""}`
      : `${humanSize(x.fait, l)}${x.total ? ` / ${humanSize(x.total, l)}` : ""}${vit}`;
  }
  if (x.etat === "attente") return "…";
  if (x.etat === "fini") return incomplet(x) ? `${t("sftp-transfert-incomplet")} · ${messageCoeur(x.message)}` : t("sftp-transfert-fini");
  // Une copie d'hôte à hôte annulée ne laisse rien à reprendre.
  if (x.etat === "annule") return t(x.kind === "copie" ? "sftp-copie-annulee" : "sftp-transfert-annule");
  return x.message;
}

/** Un nom distant tel qu'on peut le montrer. Le nom vient du serveur : un
 *  caractère de contrôle y devient visible (`\x0A`), et une marque de sens
 *  d'écriture (U+202E…) est retirée, pour que `facture[U+202E]fdp.exe` ne se lise
 *  pas `factureexe.pdf` et qu'un saut de ligne ne découpe pas une boîte de
 *  confirmation. Pour l'affichage seulement : le nom envoyé au cœur reste le
 *  vrai. */
export function nomAffichable(nom: string): string {
  return nom
    .replace(/[\u202a-\u202e\u2066-\u2069\u200e\u200f\u061c]/g, "")
    // eslint-disable-next-line no-control-regex -- on cherche justement les contrôles
    .replace(/[\u0000-\u001f\u007f-\u009f]/g, (c) => `\\x${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`);
}

/** La clé du nombre d'éléments d'un dossier, accordée selon la langue : en
 *  français, 0 et 1 sont au singulier (« 0 élément ») ; en anglais, seul 1
 *  l'est (« 0 items », « 1 item »). */
export function cleElements(n: number, l: Langue = langue()): "sftp-element" | "sftp-elements" {
  const pluriel = l === "fr" ? n >= 2 : n !== 1;
  return pluriel ? "sftp-elements" : "sftp-element";
}

/** Ce que le cœur rend d'une copie d'hôte à hôte : le chemin créé chez la
 *  cible et les entrées d'un dossier qu'il n'a pas copiées. */
export type CopieFaite = { cible: string; ecartes: string[]; liens: string[]; refuses: string[] };

/** Noms montrés au plus dans un message, les suivants résumés par « … ». */
const NOMS_MONTRES = 5;

/** Le message d'une copie réussie, dans la langue courante. Une copie de
 *  dossier qui a écarté des entrées le dit, avec les premiers noms, pour que
 *  rien ne manque en silence. */
export function messageCopie(r: CopieFaite, direct: boolean, libelleCible: string): string {
  const base = direct ? tTexte("sftp-copie-directe-faite") : tTexte("sftp-copie-faite", { cible: libelleCible });
  const suite = (noms: string[], un: Parameters<typeof tTexte>[0], plusieurs: Parameters<typeof tTexte>[0]) => noms.length === 0 ? "" : ` ; ${tTexte(pluriel(noms.length) ? plusieurs : un, {
    n: noms.length,
    noms: noms.slice(0, NOMS_MONTRES).join(", ") + (noms.length > NOMS_MONTRES ? ", …" : ""),
  })}`;
  return base + suite(r.ecartes, "sftp-copie-ecarte", "sftp-copie-ecartes") + suite(r.liens, "sftp-copie-lien", "sftp-copie-liens")
    + suite(r.refuses, "sftp-copie-refus", "sftp-copie-refuses");
}

/** Le bouton « Annuler », tant qu'il reste quelque chose à arrêter. Une copie
 *  directe s'arrête aussi : le cœur coupe le scp de l'hôte source. */
export function boutonAnnulerVisible(etat: EtatTransfert): boolean {
  return etat === "attente" || etat === "en-cours";
}

/** Une ligne terminée (réussie, en erreur ou annulée) s'efface d'un clic ; une
 *  ligne vivante non. */
export function effacableAuClic(etat: EtatTransfert): boolean {
  return etat === "fini" || etat === "erreur" || etat === "annule";
}
