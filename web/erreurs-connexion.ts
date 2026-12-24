// Échecs de connexion : une phrase claire, une action, le détail technique.
//
// Le cœur remonte l'erreur du système ou de la bibliothèque SSH telle quelle
// (« Connection refused (os error 111) », « No common Kex algorithm… »). Elle
// reste utile à qui sait la lire, mais ne dit ni ce qui s'est passé ni quoi
// faire. Ce module la classe et l'accompagne ; il ne la remplace jamais : le
// texte d'origine suit toujours, pour un rapport de bogue ou une recherche.
//
// On reconnaît les erreurs du système par leur CODE, pas par leur texte :
// Windows traduit le texte dans la langue du poste, le code ne bouge pas.

import { nettoyerMarqueurs } from "./filters";
import { tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

export type CauseEchec =
  | "refusee"
  | "injoignable"
  | "coupee"
  | "nom-introuvable"
  | "algorithmes"
  | "pas-ssh"
  | "authentification";

/** Codes `os error` par cause : Linux, Windows (Winsock), macOS. */
const CODES: Record<"refusee" | "injoignable" | "coupee", readonly number[]> = {
  refusee: [111, 10061, 61],
  injoignable: [113, 101, 10065, 10051, 65, 51],
  coupee: [104, 10054, 54, 32, 10053],
};

function codeSysteme(brut: string): number | null {
  const m = /\(os error (\d+)\)/.exec(brut);
  return m ? Number(m[1]) : null;
}

/** La cause reconnue d'un échec, ou `null` si le message ne dit rien de sûr. */
export function causeEchec(brut: string): CauseEchec | null {
  // La résolution de nom d'abord : son erreur porte parfois un code système
  // sans rapport avec le réseau (EAI_NONAME vaut 11001 sous Windows).
  if (/failed to lookup address|Name or service not known|nodename nor servname|No such host is known|\(os error 1100[1-4]\)/i.test(brut)) {
    return "nom-introuvable";
  }
  const code = codeSysteme(brut);
  if (code !== null) {
    for (const cause of ["refusee", "injoignable", "coupee"] as const) {
      if (CODES[cause].includes(code)) return cause;
    }
  }
  if (/No common \w+ algorithm|Key exchange (init )?failed|Unknown algorithm/.test(brut)) return "algorithmes";
  if (/invalid SSH version string|Bad packet size|Inconsistent state of the protocol/.test(brut)) return "pas-ssh";
  if (/Connection closed by the remote side|Disconnected\b/.test(brut)) return "coupee";
  if (/^Authentification échouée pour /.test(brut)) return "authentification";
  return null;
}

export interface EchecExplique {
  /** Ce qui s'est passé, en une phrase. */
  resume: string;
  /** Ce qu'on peut faire, ou `null` quand l'erreur n'est pas reconnue. */
  action: string | null;
  /** Le message d'origine, précédé de « Détail technique », ou `null`. */
  detail: string | null;
}

/** Explique un échec de connexion. Non reconnu, il garde sa forme d'avant. */
export function expliquerEchec(message: string): EchecExplique {
  // Les marqueurs internes du cœur (mot de passe refusé…) ne regardent que
  // l'interface : ni à classer, ni à montrer.
  const brut = nettoyerMarqueurs(message);
  const cause = causeEchec(brut);
  const e = nettoyerMarqueurs(messageCoeur(message));
  if (cause === null) {
    return { resume: tTexte("echec-connexion", { e }), action: null, detail: null };
  }
  return {
    resume: tTexte(`echec-${cause}`),
    action: tTexte(`echec-${cause}-action`),
    detail: tTexte("echec-detail", { e }),
  };
}

/** Le même contenu sur une ligne, pour une notification. */
export function phraseEchec(brut: string): string {
  const e = expliquerEchec(brut);
  return [e.resume, e.action, e.detail].filter((x): x is string => x !== null).join(" ");
}

/** Statuts Windows d'une ouverture de session refusée, tels que CredSSP les
 *  nomme dans le diagnostic du processus de bureau distant. */
const STATUTS_BUREAU: readonly (readonly [RegExp, string])[] = [
  [/STATUS_ACCOUNT_LOCKED_OUT/, "compte-verrouille"],
  [/STATUS_PASSWORD_(EXPIRED|MUST_CHANGE)/, "mdp-expire"],
  [/STATUS_ACCOUNT_(DISABLED|EXPIRED)/, "compte-desactive"],
  [/STATUS_(ACCOUNT_RESTRICTION|INVALID_LOGON_HOURS|INVALID_WORKSTATION)/, "compte-restreint"],
  [/STATUS_LOGON_FAILURE/, "identifiants"],
  // Fins imposées par le serveur (ErrorInfo, MS-RDPBCGR 2.2.5.1.1), dans la
  // description qu'en donne IronRDP.
  [/forced logoff initiated by an administrative tool/, "fermee-admin"],
  [/disconnection was initiated by an administrative tool/, "deconnectee-admin"],
  [/idle session limit timer/, "inactivite"],
  [/active session limit timer/, "duree-limite"],
  [/Another user connected to the server/, "autre-connexion"],
  // Empreinte épinglée qui ne correspond plus (rdp-sidecar : connexion.rs,
  // vnc_tls.rs) : l'alerte doit être la cause, pas un détail replié.
  [/(Le certificat|La clé RSA) de \S+ a changé/, "empreinte-changee"],
  // Sondes TCP sans réponse en pleine session : le lien est mort.
  [/lecture PDU[\s\S]*(timed out|os error (110|10060))/, "liaison-perdue"],
  // Ultimatum MCS sans ErrorInfo : le serveur ferme sans dire pourquoi.
  [/disconnect provider ultimatum/, "ultimatum"],
];

/**
 * Ce qu'un diagnostic de bureau distant veut dire, quand il le dit sans
 * ambiguïté : un refus d'ouverture de session, ou un échec réseau au code
 * reconnu. Le processus explique déjà lui-même une coupure et un désaccord de
 * sécurité (rdp-sidecar/src/connexion.rs) : on ne les redit pas ici.
 */
export function expliquerBureau(diagnostic: string): { resume: string; action: string } | null {
  for (const [motif, cle] of STATUTS_BUREAU) {
    if (motif.test(diagnostic)) {
      return { resume: tTexte(`bureau-echec-${cle}`), action: tTexte(`bureau-echec-${cle}-action`) };
    }
  }
  const cause = causeEchec(diagnostic);
  if (cause === "refusee" || cause === "injoignable" || cause === "nom-introuvable") {
    return { resume: tTexte(`echec-${cause}`), action: tTexte(`bureau-echec-${cause}-action`) };
  }
  return null;
}

/**
 * Une erreur SFTP en cours de session, dite en clair quand sa cause est sûre.
 *
 * Le cœur enchaîne le contexte et la cause (« Lecture répertoire distant
 * /root: Permission denied: … »). Un refus du SERVEUR suit la forme de
 * russh-sftp, « code: message » ; un refus du POSTE porte un code système
 * (« os error 13 »). On les distingue ainsi : le remède n'est pas le même.
 */
export function causeSftp(brut: string): string | null {
  // Le poste d'abord : un code système dit sans ambiguïté que c'est local.
  const code = /\(os error (\d+)\)/.exec(brut)?.[1];
  if (code === "28" || code === "112" || code === "39") return "sftp-echec-disque-plein";
  if (code === "13" || code === "5") return "sftp-echec-droits-poste";
  if (/Permission denied: /.test(brut)) return "sftp-echec-droits-serveur";
  if (/No such file: /.test(brut)) return "sftp-echec-introuvable";
  if (/Operation unsupported/.test(brut)) return "sftp-echec-non-pris-en-charge";
  if (/Connection lost|No connection|\bTimeout\b|Disconnected|channel closed/i.test(brut)) return "sftp-echec-session-perdue";
  return null;
}

/** Le message à afficher : la phrase claire suivie du détail, ou le brut. */
export function messageSftp(brut: string): string {
  const cle = causeSftp(brut);
  const e = messageCoeur(brut);
  return cle === null ? e : `${tTexte(cle)} ${tTexte("echec-detail", { e })}`;
}
