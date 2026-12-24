// Un échec de connexion dit ce qui s'est passé et quoi faire,
// et garde toujours le message d'origine.
import { describe, expect, it } from "vitest";
import { causeEchec, causeSftp, expliquerBureau, expliquerEchec, messageSftp, phraseEchec } from "./erreurs-connexion";
import { EN, FR, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

describe("causeEchec", () => {
  it("reconnaît une connexion refusée par son code, sur les trois systèmes", () => {
    expect(causeEchec("Connexion SSH à srv:22: Connection refused (os error 111)")).toBe("refusee");
    // Windows traduit le texte dans la langue du poste : seul le code est sûr.
    expect(causeEchec("Connexion SSH à srv:22: Aucune connexion n’a pu être établie car l’ordinateur cible l’a expressément refusée. (os error 10061)")).toBe("refusee");
    expect(causeEchec("Connexion SSH à srv:22: Connection refused (os error 61)")).toBe("refusee");
  });

  it("reconnaît un hôte injoignable et une connexion coupée", () => {
    expect(causeEchec("Connexion SSH à 10.9.9.9:22: No route to host (os error 113)")).toBe("injoignable");
    expect(causeEchec("Connexion SSH à srv:22: Network is unreachable (os error 101)")).toBe("injoignable");
    expect(causeEchec("Connexion SSH à srv:22: (os error 10054)")).toBe("coupee");
    expect(causeEchec("Connexion SSH à srv:22: Connection closed by the remote side")).toBe("coupee");
  });

  it("reconnaît un nom introuvable avant tout code système", () => {
    expect(causeEchec("Connexion SSH à nimporte:22: failed to lookup address information: Name or service not known")).toBe("nom-introuvable");
    expect(causeEchec("Connexion SSH à nimporte:22: Hôte inconnu. (os error 11001)")).toBe("nom-introuvable");
  });

  it("reconnaît l'absence d'algorithme commun et un port qui n'est pas SSH", () => {
    expect(causeEchec('Connexion SSH à vieux:22: No common Kex algorithm - ours: ["a"], theirs: ["b"]')).toBe("algorithmes");
    expect(causeEchec("Connexion SSH à web:80: invalid SSH version string")).toBe("pas-ssh");
  });

  it("reconnaît un refus d'authentification du cœur", () => {
    expect(causeEchec("Authentification échouée pour root. Le serveur propose encore : publickey.")).toBe("authentification");
  });

  it("explique un mot de passe refusé sans montrer le marqueur interne", () => {
    const e = expliquerEchec("[AVASH_PASSWORD_REFUSED] Authentification échouée pour root. Le serveur propose encore : password.");
    expect(e.action).not.toBeNull();
    expect(e.detail).toContain(messageCoeur("Authentification échouée pour root. Le serveur propose encore : password."));
    expect(e.detail).not.toContain("[AVASH_");
  });

  it("ne devine rien d'un message inconnu ni d'un délai déjà expliqué par le cœur", () => {
    expect(causeEchec("srv:22 n'a pas répondu en 10 s (connexion TCP sans réponse : hôte éteint, injoignable, ou pare-feu qui ignore la demande ?).")).toBeNull();
    expect(causeEchec("Répertoire personnel introuvable")).toBeNull();
  });
});

// L'exécuteur de CI peut tourner en anglais : on compare donc aux
// traductions de la langue en cours, pas à des phrases françaises en dur.
describe("expliquerEchec", () => {
  it("accompagne une erreur reconnue d'une action et garde le message d'origine", () => {
    const brut = "Connexion SSH à srv:22: Connection refused (os error 111)";
    const e = expliquerEchec(brut);
    expect(e.resume).toBe(tTexte("echec-refusee"));
    expect(e.action).toBe(tTexte("echec-refusee-action"));
    expect(e.detail).toContain(messageCoeur(brut));
    expect(phraseEchec(brut)).toBe(`${e.resume} ${e.action} ${e.detail}`);
  });

  it("laisse une erreur inconnue sous sa forme d'avant", () => {
    const brut = "Répertoire personnel introuvable";
    const e = expliquerEchec(brut);
    expect(e).toEqual({ resume: tTexte("echec-connexion", { e: messageCoeur(brut) }), action: null, detail: null });
    expect(phraseEchec(brut)).toBe(e.resume);
  });

  it("chaque cause a sa phrase et son action dans les deux langues", () => {
    for (const cause of ["refusee", "injoignable", "coupee", "nom-introuvable", "algorithmes", "pas-ssh", "authentification"]) {
      for (const dico of [FR, EN]) {
        expect(dico[`echec-${cause}`], cause).toBeTruthy();
        expect(dico[`echec-${cause}-action`], cause).toBeTruthy();
      }
    }
  });
});

describe("expliquerBureau", () => {
  it("dit en clair un refus d'ouverture de session Windows", () => {
    // Message de CredSSP pour un mot de passe refusé (rdp-sidecar).
    const diag = "InvalidToken: CredSSP server returned an error status; status is STATUS_LOGON_FAILURE";
    expect(expliquerBureau(diag)).toEqual({
      resume: tTexte("bureau-echec-identifiants"),
      action: tTexte("bureau-echec-identifiants-action"),
    });
    expect(expliquerBureau("status is STATUS_ACCOUNT_LOCKED_OUT")?.resume).toBe(tTexte("bureau-echec-compte-verrouille"));
    expect(expliquerBureau("status is STATUS_PASSWORD_MUST_CHANGE")?.resume).toBe(tTexte("bureau-echec-mdp-expire"));
    expect(expliquerBureau("status is STATUS_ACCOUNT_DISABLED")?.resume).toBe(tTexte("bureau-echec-compte-desactive"));
    expect(expliquerBureau("status is STATUS_INVALID_LOGON_HOURS")?.resume).toBe(tTexte("bureau-echec-compte-restreint"));
  });

  it("dit en clair une fin imposée par le serveur", () => {
    // Texte du processus RDP : « Le serveur a mis fin à la session : » suivi
    // de la description IronRDP de l'ErrorInfo.
    const fin = (d: string) => expliquerBureau(`Le serveur a mis fin à la session : [Protocol independent error] ${d}`)?.resume;
    expect(fin("The disconnection was due to a forced logoff initiated by an administrative tool on the server in another session")).toBe(tTexte("bureau-echec-fermee-admin"));
    expect(fin("The disconnection was initiated by an administrative tool on the server in another session")).toBe(tTexte("bureau-echec-deconnectee-admin"));
    expect(fin("The idle session limit timer on the server has elapsed")).toBe(tTexte("bureau-echec-inactivite"));
    expect(fin("The active session limit timer on the server has elapsed")).toBe(tTexte("bureau-echec-duree-limite"));
    expect(fin("Another user connected to the server, forcing the disconnection of the current connection")).toBe(tTexte("bureau-echec-autre-connexion"));
    // xrdp dont le bureau ne démarre pas : ultimatum MCS, sans ErrorInfo.
    expect(expliquerBureau("Error: [decode error] decode error\n\nCaused by:\n    [decode_send_data_indication] other (received disconnect provider ultimatum)")?.resume).toBe(tTexte("bureau-echec-ultimatum"));
  });

  it("met l'empreinte changée et la liaison perdue en cause principale", () => {
    expect(expliquerBureau("Le certificat de 192.0.2.7:3389 a changé.\n\nSoit le serveur a été réinstallé, soit quelqu'un intercepte la connexion.")?.resume).toBe(tTexte("bureau-echec-empreinte-changee"));
    expect(expliquerBureau("La clé RSA de srv:3389 a changé.")?.resume).toBe(tTexte("bureau-echec-empreinte-changee"));
    expect(expliquerBureau("Error: lecture PDU\n\nCaused by:\n    Connection timed out (os error 110)")?.resume).toBe(tTexte("bureau-echec-liaison-perdue"));
    expect(expliquerBureau("Error: lecture PDU\n\nCaused by:\n    (os error 10060)")?.resume).toBe(tTexte("bureau-echec-liaison-perdue"));
  });

  it("dit en clair un port fermé, un hôte injoignable et un nom introuvable", () => {
    expect(expliquerBureau("connexion TCP : Connection refused (os error 111)")?.action).toBe(tTexte("bureau-echec-refusee-action"));
    expect(expliquerBureau("connexion TCP : (os error 10065)")?.resume).toBe(tTexte("echec-injoignable"));
    expect(expliquerBureau("failed to lookup address information")?.resume).toBe(tTexte("echec-nom-introuvable"));
  });

  it("se tait sur ce que le processus explique déjà lui-même", () => {
    // Coupure et désaccord de sécurité ont leur propre texte côté sidecar :
    // les redire ici ferait deux explications qui peuvent diverger.
    expect(expliquerBureau("Le serveur a coupé la connexion (os error 10054)")).toBeNull();
    expect(expliquerBureau("client advertised HYBRID | HYBRID_EX, but server selected STANDARD_RDP_SECURITY")).toBeNull();
    expect(expliquerBureau("")).toBeNull();
  });

  it("chaque refus a sa phrase et son action dans les deux langues", () => {
    const cles = ["identifiants", "compte-verrouille", "mdp-expire", "compte-desactive", "compte-restreint"].flatMap((c) => [`bureau-echec-${c}`, `bureau-echec-${c}-action`]);
    for (const cle of [...cles, "bureau-echec-refusee-action", "bureau-echec-injoignable-action", "bureau-echec-nom-introuvable-action"]) {
      expect(FR[cle], cle).toBeTruthy();
      expect(EN[cle], cle).toBeTruthy();
    }
  });
});

describe("erreurs SFTP", () => {
  it("distingue un refus du serveur d'un refus du poste", () => {
    // Forme de russh-sftp (« code: message ») derrière le contexte du cœur.
    expect(causeSftp("Lecture répertoire distant /root: Permission denied: Permission denied")).toBe("sftp-echec-droits-serveur");
    // Même mot, mais code système : c'est le dossier local qui refuse.
    expect(causeSftp("Création local /home/x/a.part: Permission denied (os error 13)")).toBe("sftp-echec-droits-poste");
    expect(causeSftp("Création local C:\\x\\a.part: Accès refusé. (os error 5)")).toBe("sftp-echec-droits-poste");
  });

  it("reconnaît un disque plein sous Linux, Windows et macOS", () => {
    expect(causeSftp("Écriture locale: No space left on device (os error 28)")).toBe("sftp-echec-disque-plein");
    expect(causeSftp("Écriture locale: Espace insuffisant sur le disque. (os error 112)")).toBe("sftp-echec-disque-plein");
  });

  it("reconnaît un élément disparu, une opération refusée et une session perdue", () => {
    expect(causeSftp("Ouverture distant /tmp/a: No such file: No such file")).toBe("sftp-echec-introuvable");
    expect(causeSftp("Renommage a → b: Operation unsupported: ")).toBe("sftp-echec-non-pris-en-charge");
    expect(causeSftp("Lecture distante: Connection lost")).toBe("sftp-echec-session-perdue");
    expect(causeSftp("Lecture distante: Timeout")).toBe("sftp-echec-session-perdue");
  });

  it("garde le message d'origine, et ne touche pas à un message inconnu", () => {
    const brut = "Lecture répertoire distant /root: Permission denied: Permission denied";
    expect(messageSftp(brut)).toBe(`${tTexte("sftp-echec-droits-serveur")} ${tTexte("echec-detail", { e: messageCoeur(brut) })}`);
    expect(causeSftp("Suppression du dossier /a (doit être vide): Failure: ")).toBeNull();
    expect(messageSftp("Suppression du dossier /a (doit être vide): Failure: ")).toBe(messageCoeur("Suppression du dossier /a (doit être vide): Failure: "));
  });

  it("chaque cause a sa phrase dans les deux langues", () => {
    for (const cle of ["sftp-echec-droits-serveur", "sftp-echec-introuvable", "sftp-echec-non-pris-en-charge", "sftp-echec-session-perdue", "sftp-echec-droits-poste", "sftp-echec-disque-plein"]) {
      expect(FR[cle], cle).toBeTruthy();
      expect(EN[cle], cle).toBeTruthy();
    }
  });
});
