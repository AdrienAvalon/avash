// File des transferts SFTP : états et décisions, sans DOM.
//
// Les décisions (qui part, comment une issue se classe, ce que la ligne
// affiche, quand le bouton « Annuler » a un sens) sont ici, testées sans
// document ; sftp.ts ne garde que le câblage et le rendu de chaque ligne.

import { humanSize } from "./filters";
import { messageSftp } from "./erreurs-connexion";
import { langue, pluriel, t, tTexte, type Langue } from "./i18n";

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
  /** Arrivé, mais avec des éléments en moins : la ligne reste jusqu'au clic. */
  incomplet: boolean;
  lancer: () => Promise<Issue>;
  /** Pour la vitesse : dernier point mesuré. */
  dernierT: number;
  dernierFait: number;
  /** Session d'origine, pour rafraîchir sa liste à la fin. */
  session: S;
  /** Copie directe (scp menée par l'hôte source) : le cœur n'émet aucune
   *  progression pour elle, la ligne ne doit pas dire « 0 o ». */
  direct: boolean;
};

/** Ce qu'un transfert réussi rend : de quoi l'annoncer, et s'il manque quelque
 *  chose. Jamais relu dans le message, où un nom de fichier dit ce qu'il veut. */
export type Issue = { message: string; incomplet: boolean };

/** Le texte exact que le cœur rend pour un transfert annulé (`sftp::ANNULE`). */
const ANNULE = "Transfert annulé.";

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
  id: number, kind: SorteTransfert, nom: string, session: S, lancer: (id: number) => Promise<Issue>, direct = false,
): Transfert<S> {
  return {
    id, kind, nom, fichier: "", fait: 0, total: 0, termines: 0, nombre: 1,
    etat: "attente", vitesse: 0, message: "", incomplet: false, lancer: () => lancer(id),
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

/** Classe l'issue d'un transfert. Le cœur dit « Transfert annulé. », et rien
 *  d'autre, quand l'annulation a pris : la ligne passe « annulé » (reprise possible), pas
 *  « erreur ». Un succès remplit la barre même si aucun événement de
 *  progression n'est arrivé (copie directe, fichier vide). */
export function conclure(x: Transfert, issue: { ok: true; fait: Issue } | { ok: false; erreur: string }): void {
  if (issue.ok) {
    x.etat = "fini";
    x.message = issue.fait.message;
    x.incomplet = issue.fait.incomplet;
    x.fait = x.total || x.fait;
  } else {
    x.etat = issue.erreur === ANNULE ? "annule" : "erreur";
    x.message = x.etat === "erreur" ? texteAffichable(messageSftp(issue.erreur)) : issue.erreur;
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
  if (x.etat === "fini") return x.incomplet ? `${t("sftp-transfert-incomplet")} · ${x.message}` : t("sftp-transfert-fini");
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

/** Un message du cœur ou du serveur, où des noms distants se mêlent au texte :
 *  comme `nomAffichable`, ses retours à la ligne gardés. */
function texteAffichable(texte: string): string {
  return texte.split(/\r?\n/).map(nomAffichable).join("\n");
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

/** Des noms que le cœur borne : leur nombre, et les premiers. */
type Noms = { n: number; premiers: string[] };

/** Ce que le cœur rend d'un téléchargement ou d'un envoi (`TransfertFait`). */
export type TransfertFait = {
  chemin: string; octets: number | null;
  transcrits: Noms; ecartes: Noms; differents: Noms; liens: Noms; refuses: Noms; non_utf8: Noms; restes: Noms;
};

type Cle = Parameters<typeof tTexte>[0];

/** Le bilan d'un transfert réussi, dans la langue courante : `base`, puis chaque
 *  liste non vide, comptée et nommée. `manque` : ce qui n'est pas arrivé. */
function bilan(base: string, volets: { noms: Noms; un: Cle; plusieurs: Cle; manque: boolean }[]): Issue {
  const dits = volets.filter(({ noms }) => noms.n > 0);
  const sep = langue() === "fr" ? " ; " : "; ";
  return {
    message: [base, ...dits.map(({ noms, un, plusieurs }) => tTexte(pluriel(noms.n) ? plusieurs : un, {
      n: noms.n,
      noms: noms.premiers.map(nomAffichable).join(", ") + (noms.n > noms.premiers.length ? ", …" : ""),
    }))].join(sep),
    incomplet: dits.some((v) => v.manque),
  };
}

/** Ce qu'un téléchargement ou un envoi a fait. Un nom transcrit pour Windows est
 *  arrivé, un fichier provisoire resté chez le serveur ne manque à personne :
 *  ils se disent sans rendre le transfert incomplet. */
export function messageTransfert(r: TransfertFait): Issue {
  const chemin = nomAffichable(r.chemin);
  return bilan(r.octets === null ? chemin : tTexte("sftp-bilan-recu", { chemin, n: r.octets }), [
    { noms: r.transcrits, un: "sftp-bilan-transcrit", plusieurs: "sftp-bilan-transcrits", manque: false },
    { noms: r.ecartes, un: "sftp-bilan-ecarte", plusieurs: "sftp-bilan-ecartes", manque: true },
    { noms: r.differents, un: "sftp-bilan-different", plusieurs: "sftp-bilan-differents", manque: true },
    { noms: r.liens, un: "sftp-copie-lien", plusieurs: "sftp-copie-liens", manque: true },
    { noms: r.refuses, un: "sftp-copie-refus", plusieurs: "sftp-copie-refuses", manque: true },
    { noms: r.non_utf8, un: "sftp-bilan-non-utf8", plusieurs: "sftp-bilan-non-utf8-pluriel", manque: true },
    { noms: r.restes, un: "sftp-bilan-reste", plusieurs: "sftp-bilan-restes", manque: false },
  ]);
}

/** Ce qu'une copie d'hôte à hôte a fait. Une copie de dossier qui a écarté des
 *  entrées le dit, avec les premiers noms, pour que rien ne manque en silence. */
export function messageCopie(r: CopieFaite, direct: boolean, libelleCible: string): Issue {
  const base = direct ? tTexte("sftp-copie-directe-faite") : tTexte("sftp-copie-faite", { cible: libelleCible });
  const borner = (noms: string[]): Noms => ({ n: noms.length, premiers: noms.slice(0, NOMS_MONTRES) });
  return bilan(base, [
    { noms: borner(r.ecartes), un: "sftp-copie-ecarte", plusieurs: "sftp-copie-ecartes", manque: true },
    { noms: borner(r.liens), un: "sftp-copie-lien", plusieurs: "sftp-copie-liens", manque: true },
    { noms: borner(r.refuses), un: "sftp-copie-refus", plusieurs: "sftp-copie-refuses", manque: true },
  ]);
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
