// Le shell a-t-il rendu la main ? Fonctions pures, sans pilote : les
// scénarios de journal-doc.spec.js s'en servent pour attendre une condition
// avant de taper la ligne suivante, et scripts/tests/e2e-retour-du-shell.mjs
// les fixe sur les formes relevées.

/** Les lignes telles qu'un terminal les montre : séquences d'échappement
 *  retirées, dernier état de chaque ligne redessinée par retour chariot.
 *  ConPTY (Windows) passe à la ligne en plaçant le curseur en colonne 1. */
export function lignesDe(brut) {
  /* eslint-disable no-control-regex */
  const nu = String(brut)
    .replace(/\x1b\[\d+;1H/g, "\n")
    .replace(/\x1b\][\s\S]*?(\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-9;?<>=]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[()][\s\S]|\x1b[=>78]/g, "");
  /* eslint-enable no-control-regex */
  return nu.split("\n").map((l) => l.split("\r").filter((m) => m.trim() !== "").at(-1)?.trim() ?? "");
}

/* eslint-disable no-control-regex */
/** La fin de commande que le shell annonce (OSC 133 ; D) : bash et zsh tels
 *  que les scénarios les préparent l'écrivent en tête de leur invite. */
const FIN_DE_COMMANDE = /\x1b\]133;D/g;
/** fish 4 annonce la ligne qu'il lance : c'est à cela qu'on le reconnaît. */
const LANCEE_PAR_FISH = /\x1b\]133;C;cmdline_url=/;
/** La fin de l'invite (OSC 133 ; B), que fish 4 écrit. */
const FIN_D_INVITE = /\x1b\]133;B/;
/** Le début d'invite de fish 4.0, qui ne la termine jamais par 133 ; B ;
 *  fish 4.1 et suivants posent click_events et écrivent B. */
const INVITE_SANS_FIN = /\x1b\]133;A(?![^\x07\x1b]*click_events)/;
/* eslint-enable no-control-regex */

/** Les invites des shells qui n'annoncent rien, seules sur leur ligne.
 *
 *  - Windows : un chemin suivi de `>`, avec ou sans `PS ` (PowerShell), avec
 *    ou sans `utilisateur@machine ` devant (cmd.exe derrière OpenSSH Server :
 *    `alice@poste C:\Users\alice>`) ;
 *  - fish sans OSC 133 (fish 3, celui d'Ubuntu 24.04) : `utilisateur@machine
 *    chemin>`, avec le code de la commande précédente entre crochets quand
 *    elle a échoué (`alice@localhost /v/log [127]>`, ou `[0|1]` pour un
 *    tube), `#` pour root. */
const INVITES = [
  /^(\S+@\S+ )?(PS )?[A-Za-z]:\\[^>]*>$/,
  /^\S+@\S+ \S+( \[\d+(\|\d+)*\])?[>#]$/,
];

/** Vrai quand la dernière ligne affichée est une invite seule. */
export function estUneInvite(ligne) {
  return INVITES.some((i) => i.test(ligne));
}

/** Le shell a rendu la main après une ligne tapée : `brut` est ce que le
 *  terminal a reçu depuis juste AVANT la frappe.
 *
 *  - Il a annoncé la fin de la commande (bash, zsh préparés). fish 4
 *    l'annonce aussi, puis interroge le terminal (couleur de fond, position
 *    du curseur, attributs) avant de dessiner son invite : il n'a rendu la
 *    main qu'une fois l'invite finie (OSC 133 ; B après la fin de commande).
 *    Taper entre les deux, c'est taper en avance.
 *  - Sans annonce, la dernière ligne affichée est une invite seule, venue
 *    après au moins une autre ligne (l'écho de ce qui a été tapé). */
export function aRenduLaMain(brut) {
  const texte = String(brut);
  const fins = [...texte.matchAll(FIN_DE_COMMANDE)];
  const lignes = lignesDe(texte).filter((l) => l !== "");
  if (fins.length > 0) {
    if (!LANCEE_PAR_FISH.test(texte)) return true;
    const apres = texte.slice(fins.at(-1).index);
    if (FIN_D_INVITE.test(apres)) return true;
    // fish 4.0 n'écrit pas 133 ; B et n'interroge pas le terminal : son
    // invite (133 ; A sans click_events) se reconnaît à sa forme.
    return INVITE_SANS_FIN.test(apres) && estUneInvite(lignes.at(-1) ?? "");
  }
  return lignes.length > 1 && estUneInvite(lignes.at(-1));
}
