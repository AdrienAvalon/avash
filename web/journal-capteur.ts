// Relevé des commandes passées dans un terminal SSH, pour le journal des
// commandes.
//
// On ne note pas les frappes : un `↑ ↑ ← ← Suppr 2 Entrée` ne dit pas quelle
// commande est partie. On note la ligne telle que le terminal l'affiche quand
// elle part, complétion et rappel d'historique compris. Ce qui ne s'affiche
// pas n'est donc jamais noté : un mot de passe tapé à l'invite de `sudo`, que
// le serveur n'écrit pas à l'écran, n'entre pas dans le journal.
//
// Deux façons de savoir où commence la commande :
// - les marqueurs OSC 133 (intégration du shell des terminaux modernes) :
//   `B` à la fin de l'invite, `C` quand la commande part, `D;code` quand elle
//   finit. Exacts, et donnent le code de retour ; entre `C` et `D`, ce qu'on
//   tape va au programme qui tourne, pas au shell, et n'est pas noté, sauf si
//   le shell le reprend ensuite : une ligne tapée en avance, qu'il réaffiche
//   à son invite avant de la lancer (voir `fileAvance`) ;
// - sans eux, la position du curseur à la première frappe : c'est la fin de
//   l'invite, la commande va de là à la fin de la ligne (et des lignes qui la
//   prolongent quand elle dépasse la largeur).
//
// La ligne est lue une fois l'écho revenu : sur une liaison lente, Entrée part
// avant que l'écho des dernières lettres ne soit affiché. On attend que le
// curseur ait quitté la ligne de la commande (le serveur renvoie le retour à
// la ligne après la commande), au plus `ATTENTE_ECHO_MS`.
//
// Rien n'est noté en plein écran (vim, less, top : tampon alternatif), ni une
// ligne qui commence par une espace (le cœur la refuse aussi, comme
// `HISTCONTROL=ignorespace`).

import type { IMarker, Terminal } from "@xterm/xterm";

/** Au-delà, la ligne est lue telle qu'elle est, écho complet ou non. */
export const ATTENTE_ECHO_MS = 1500;

/** Au plus, les lignes tapées pendant qu'une commande tourne et gardées pour
 *  le cas où le shell les reprendrait (voir `fileAvance`) : les dernières,
 *  celles qu'un programme a lues (`cat > fichier`) sont les plus anciennes. */
const AVANCE_MAX = 16;

/** Au-delà, une ligne tapée en avance n'est plus gardée : elle ne sera pas
 *  notée. */
const AVANCE_LONGUEUR_MAX = 4096;

/** Au plus, les lignes (prolongements compris) parcourues pour retrouver une
 *  commande à l'écran : une sortie abondante ne coûte pas un parcours entier
 *  de l'historique du terminal. */
const GROUPES_MAX = 200;

/** Ce que le capteur lit du terminal : de quoi tester sur un vrai xterm sans
 *  l'afficher. */
export type TerminalLu = Pick<Terminal, "buffer" | "cols" | "registerMarker" | "parser" | "onWriteParsed">;

/** Les réponses que le terminal envoie de lui-même au serveur (position du
 *  curseur, attributs, couleurs, focus, souris) : elles passent par le même
 *  canal que les frappes mais ne sont pas tapées. */
export function estReponseTerminal(data: string): boolean {
  // Les séquences du terminal sont faites de caractères de contrôle : c'est
  // précisément ce qu'on cherche à reconnaître.
  /* eslint-disable no-control-regex */
  return /^\x1b\[\??[\d;]*[Rcn]$/.test(data) // position, attributs, état
    || /^\x1b\[[IO]$/.test(data) // focus
    || /^\x1b\[<[\d;]+[Mm]$/.test(data) || /^\x1b\[M/.test(data) // souris
    || /^\x1b[\]P][\s\S]*(\x07|\x1b\\)$/.test(data); // OSC et DCS
  /* eslint-enable no-control-regex */
}

/** Où commence une commande : un repère d'xterm, qui suit la ligne quand
 *  l'écran défile, et la ligne absolue au moment de la pose, qui sert quand le
 *  repère a disparu (un effacement d'écran, ED 2, supprime les repères des
 *  lignes effacées). */
type Depart = { marqueur: IMarker; x: number; y: number };
type EnAttente = {
  depart: Depart | null;
  finale: IMarker;
  /** La ligne absolue de `finale` à la pose. */
  yFinale: number;
  /** Ce qui a été tapé, quand on peut en déduire la ligne (voir `tapeSimple`). */
  attendu: string | null;
  /** La ligne sans ce qui avait été tapé pendant la commande précédente
   *  (voir `reste`), cherchée quand `attendu` n'est pas à l'écran. */
  secours: string | null;
  limite: number;
  minuteur: ReturnType<typeof setTimeout>;
};

/** La ligne que des frappes produisent quand elles ne sont que des caractères
 *  ordinaires (effacement arrière compris, collage compris) ; `null` dès
 *  qu'une touche d'édition, une flèche ou une tabulation s'en mêle : la ligne
 *  ne se déduit plus des frappes, seul l'écran la connaît. */
export function tapeSimple(frappes: string): string | null {
  // Les retours chariot d'un collage encadré (bracketed paste) sont du texte :
  // le shell les insère dans la ligne sans l'exécuter, et la commande partira
  // à l'Entrée tapée ensuite, toutes ses lignes ensemble.
  // eslint-disable-next-line no-control-regex -- les marques du collage sont des contrôles
  const sansCollage = frappes.replace(/\x1b\[200~([\s\S]*?)(\x1b\[201~|$)/g, (_, corps: string) => corps.replace(/\r\n?/g, "\n"));
  let ligne = "";
  for (const c of sansCollage) {
    if (c === "\x7f" || c === "\b") ligne = [...ligne].slice(0, -1).join("");
    else if (c === "\n") ligne += c;
    else if (c < " " || c === "\x1b") return null;
    else ligne += c;
  }
  return ligne;
}

/** Un collage encadré est-il ouvert dans ces frappes, sans être refermé ? */
function collageOuvert(frappes: string): boolean {
  return frappes.lastIndexOf("\x1b[200~") > frappes.lastIndexOf("\x1b[201~");
}

/** La place de l'Entrée dans `data`, hors d'un collage encadré (ouvert dans
 *  `avant` ou dans `data`) ; -1 sans Entrée. Un collage de plusieurs lignes
 *  arrive d'un bloc, ses retours chariot compris : ils ne valident rien, le
 *  shell attend l'Entrée qui suit, et la commande se note entière. */
function entreeHorsCollage(avant: string, data: string): number {
  let ouvert = collageOuvert(avant);
  for (let i = 0; i < data.length; i++) {
    if (data.startsWith("\x1b[200~", i)) ouvert = true;
    else if (data.startsWith("\x1b[201~", i)) ouvert = false;
    else if (data[i] === "\r" && !ouvert) return i;
  }
  return -1;
}

/** Le répertoire que dit une séquence OSC 7 (`file://hôte/chemin`), décodé ;
 *  `null` si ce n'est pas une URL `file:` lisible. Le chemin vient du serveur :
 *  on refuse les caractères de contrôle et on borne la longueur, il finit dans
 *  un journal. */
function repertoireDeOsc7(data: string): string | null {
  const m = /^file:\/\/[^/]*(\/.*)$/s.exec(data);
  if (!m) return null;
  let chemin: string;
  try {
    chemin = decodeURIComponent(m[1]);
  } catch {
    return null;
  }
  // eslint-disable-next-line no-control-regex -- on cherche justement les contrôles
  if (chemin.length > 4096 || /[\x00-\x1f\x7f]/.test(chemin)) return null;
  return chemin;
}

/** Rend le repère d'un départ à xterm. Un repère vit tant que sa ligne est
 *  dans l'historique et abonne trois écouteurs à la liste des lignes : un
 *  repère oublié sans `dispose()` coûte à chaque ligne qui défile. */
function liberer(depart: Depart | null): void {
  depart?.marqueur.dispose();
}

export class CapteurCommandes {
  private debut: Depart | null = null;
  private invite: Depart | null = null; // OSC 133;B
  private attente: EnAttente | null = null;
  /** Les frappes depuis le début de la ligne en cours. */
  private tape = "";
  /** Ce que le capteur a vu et décidé, en nombres, sans rien de ce qui a été
   *  tapé : de quoi diagnostiquer un journal qui reste vide.
   *  `formes` garde les dernières frappes avec chaque caractère imprimable
   *  remplacé par « x » : leur forme (une Entrée en `\r`, une séquence),
   *  jamais leur contenu. */
  readonly diagnostic: { compteurs: Record<string, number>; formes: string[] } = { compteurs: {}, formes: [] };

  private compter(cle: string): void {
    this.diagnostic.compteurs[cle] = (this.diagnostic.compteurs[cle] ?? 0) + 1;
  }
  /** Le shell envoie `C` : la fin de l'invite et le départ sont exacts. */
  private oscComplet = false;
  /** Entre `C` et `D` : une commande tourne, ce qu'on tape ne va pas au shell. */
  private enCommande = false;
  /** Le dernier répertoire annoncé par OSC 7, joint à chaque commande notée. */
  private cwd: string | null = null;
  /** Une commande a été notée et son code n'est pas encore venu. */
  private codeAttendu = false;
  /** Avec les marqueurs OSC 133, les lignes lues depuis la dernière invite,
   *  en attente du `C` : une commande de plusieurs lignes (suite par une
   *  barre oblique inverse, here-doc, collage encadré) ne part qu'à sa
   *  dernière ligne, et se note entière, en une seule commande (sinon
   *  `cat <<FIN` serait noté sans son document). */
  private suite: string[] = [];
  /** Une fin (`D`) est venue sans `C` derrière des lignes lues : son code,
   *  `null` s'il n'était pas lisible, `undefined` sans fin en suspens. */
  private finSansC: number | null | undefined = undefined;
  /** Avec les marqueurs OSC 133, la première ligne de la commande en cours a
   *  été écartée pour son espace de tête : ses lignes suivantes le sont aussi,
   *  jusqu'au `C`, `A` ou `D` qui suit, ou Ctrl+C. */
  private ligneEcartee = false;
  /** Avec les marqueurs OSC 133, les frappes parties pendant qu'une commande
   *  tourne, depuis la dernière Entrée. Elles vont au programme, ou restent
   *  dans le tampon du terminal distant et le shell les lira à son retour :
   *  on ne le sait pas encore. `null` : trop longues pour être gardées. */
  private avance: string | null = "";
  /** Les lignes validées (Entrée) pendant qu'une commande tournait : ce que
   *  leurs frappes donnent (`tapeSimple`), `null` quand elles ne le disent
   *  pas. Le shell qui les reprend les réaffiche à son invite puis envoie
   *  `C` : c'est là, et seulement si l'écran la montre après la fin de la
   *  commande précédente, qu'une ligne est notée (`echo avance` tapé pendant
   *  `sleep 3; echo termine`). Un mot de passe tapé à
   *  l'invite de `sudo` passe par ici aussi : jamais réaffiché, il n'est
   *  jamais noté, et la file est vidée dès que le shell a repris la main
   *  (`ATTENTE_ECHO_MS` après la fin de la commande, ou au `C` suivant). */
  private fileAvance: (string | null)[] = [];
  /** Avec les marqueurs OSC 133, les lignes validées alors que la précédente
   *  attendait encore son écho ou que d'autres attendaient déjà ici (liaison
   *  lente : `make` Entrée, puis une seconde ligne et Entrée avant que
   *  l'écho ne revienne). Le shell ne les lira qu'après la précédente : les
   *  lire à l'écran maintenant noterait autre chose (son écho à elle). Au `C`
   *  de la précédente, elles rejoignent `fileAvance`, et chacune est notée
   *  comme une ligne tapée en avance, si le shell la réaffiche à son invite
   *  puis la lance. */
  private fileApres: (string | null)[] = [];
  /** La ligne absolue du curseur à la dernière Entrée d'une ligne non vide,
   *  jusqu'au `C` ou à l'invite suivante : tant que le curseur ne l'a pas
   *  quittée, l'écho de cette Entrée n'est pas revenu, et une nouvelle Entrée
   *  valide une ligne qui partira derrière elle (`fileApres`). */
  private yValidee: number | null = null;
  /** Où était le curseur à la fin de la commande, quand des lignes tapées en
   *  avance attendent : elles ne sont cherchées qu'à partir de là. Plus haut,
   *  il y a leur écho brut (le terminal distant l'écrit pendant que la
   *  commande tourne), qui ne dit pas que le shell les a lancées : la réponse
   *  tapée à la question d'un programme s'y affiche aussi. */
  private finCommande: Depart | null = null;
  private minuteurAvance: ReturnType<typeof setTimeout> | null = null;
  /** Ce qui a été tapé pendant la commande précédente après sa dernière
   *  Entrée, quand elle a fini. Deux cas, qu'on ne sait pas départager ici :
   *  le shell le lit à son retour et la ligne en cours commence par là (`echo
   *  de` tapé en avance, `ux` à l'invite) ; ou le programme l'avait lu (le
   *  `q` qui quitte `top`) et la ligne ne le porte pas.
   *  L'écran tranche : la ligne est cherchée avec, puis sans. */
  private reste: string | null = null;
  /** À la première frappe à l'invite, le shell avait réaffiché `reste` : la
   *  ligne commence avant la position de cette frappe. */
  private resteVisible = false;
  private readonly abonnements: { dispose(): void }[] = [];

  constructor(
    private readonly term: TerminalLu,
    private readonly noter: (commande: string, cwd: string | null) => void,
    private readonly noterCode: (code: number) => void,
    private readonly actif: () => boolean,
    /** Retient-on la forme des frappes ? Par défaut quand le capteur est
     *  actif ; l'application la restreint au journal des commandes allumé : le
     *  capteur tourne toujours (journal de session), et la longueur d'un mot
     *  de passe tapé ne doit pas être gardée pour autant. */
    private readonly garderFormes: () => boolean = actif,
  ) {
    this.abonnements.push(
      term.parser.registerOscHandler(133, (data) => {
        this.surOsc133(data);
        return true;
      }),
      // Relevé même quand l'OSC 7 n'est pas pour nous : rendre `false` laisse
      // xterm traiter la séquence par défaut (il l'ignore).
      term.parser.registerOscHandler(7, (data) => {
        const cwd = repertoireDeOsc7(data);
        if (cwd !== null) this.cwd = cwd;
        return false;
      }),
      term.onWriteParsed(() => this.verifierAttente(false)),
    );
  }

  dispose(): void {
    for (const a of this.abonnements) a.dispose();
    if (this.attente) {
      clearTimeout(this.attente.minuteur);
      liberer(this.attente.depart);
      this.attente.finale.dispose();
    }
    this.attente = null;
    liberer(this.debut);
    liberer(this.invite);
    this.debut = null;
    this.invite = null;
    this.oublierAvance();
  }

  /** À appeler pour chaque donnée que le terminal envoie au serveur. */
  frappe(data: string): void {
    this.compter("frappes");
    if (!this.actif()) {
      this.compter("inactif");
      this.oublierLigne();
      this.oublierAvance();
      return;
    }
    // La forme des frappes seulement journal allumé : sa longueur dirait celle
    // d'un mot de passe tapé à l'invite de `sudo`. Le diagnostic
    // n'en a besoin que pour un journal actif qui reste vide.
    if (this.garderFormes()) {
      // eslint-disable-next-line no-control-regex -- la forme garde justement les contrôles
      this.diagnostic.formes.push(JSON.stringify(data.replace(/[^\x00-\x1f\x7f]/gu, "x").slice(0, 24)));
      if (this.diagnostic.formes.length > 12) this.diagnostic.formes.shift();
    }
    if (estReponseTerminal(data)) return this.compter("reponse-terminal");
    if (this.term.buffer.active.type === "alternate") {
      this.compter("plein-ecran");
      this.oublierLigne();
      this.oublierAvance();
      return;
    }
    if (this.oscComplet && this.enCommande) {
      this.compter("commande-en-cours");
      this.frappeEnAvance(data);
      return;
    }
    // On tape la commande suivante : celle qui a fini sans `C` est conclue.
    this.conclureSansC();
    // Ctrl+C abandonne la ligne, Ctrl+D quitte : rien à noter.
    if (data === "\x03" || data === "\x04") {
      this.compter("abandon");
      this.oublierLigne();
      this.yValidee = null;
      this.fileApres = [];
      // Les lignes déjà lues d'une commande de plusieurs lignes partent avec
      // elle : Ctrl+C à l'invite de suite abandonne le tout.
      this.suite = [];
      this.ligneEcartee = false;
      return;
    }
    if (!this.debut && !this.invite) {
      this.debut = this.ici();
      this.resteVisible = this.resteAffiche();
    }
    const entree = entreeHorsCollage(this.tape, data);
    if (entree < 0) {
      this.tape += data;
      return;
    }
    // Entrée : la ligne sera lue quand l'écho sera revenu.
    this.compter("entrees");
    const derriere = this.fileApres.length > 0
      || (this.yValidee !== null && this.ligneDuCurseur() <= this.finDuGroupe(this.yValidee));
    if (this.oscComplet && !this.enCommande && derriere) {
      // La ligne d'avant n'est pas encore partie : celle-ci la suivra.
      const ligne = tapeSimple(this.tape + data.slice(0, entree));
      this.fileApres.push(ligne !== null && ligne.length <= AVANCE_LONGUEUR_MAX ? ligne : null);
      if (this.fileApres.length > AVANCE_MAX) this.fileApres.shift();
      this.compter("validee-derriere");
      this.oublierLigne();
      return;
    }
    if (this.attente) this.verifierAttente(true);
    const depart = this.invite ?? this.debut;
    // Le repère qui ne sert pas de départ est rendu : voir `liberer`.
    if (depart !== this.debut) liberer(this.debut);
    const ligne = this.tape + data.slice(0, entree);
    const simple = tapeSimple(ligne);
    const avecReste = this.reste === null ? null : tapeSimple(this.reste + ligne);
    const attendu = simple === null ? null : (avecReste ?? simple);
    const secours = simple !== null && avecReste !== null ? simple : null;
    // Une ligne commencée pendant la commande précédente, finie avec une
    // touche d'édition, sous un shell qui ne dit pas où finit son invite
    // (pas de `B`) : la position de la première frappe à l'invite est au
    // milieu de la ligne, la lire de là en noterait un morceau. Rien n'est
    // noté ; le document signale la commande lancée sans relevé.
    const illisible = simple === null && this.resteVisible && !this.invite;
    this.debut = null;
    this.invite = null;
    this.tape = "";
    this.reste = null;
    this.resteVisible = false;
    if (illisible) {
      this.compter("avance-illisible");
      liberer(depart);
      return;
    }
    const finale = this.term.registerMarker(0);
    const yFinale = this.ligneDuCurseur();
    this.yValidee = simple !== null && simple.trim() === "" ? null : yFinale;
    this.attente = {
      depart,
      finale,
      yFinale,
      attendu,
      secours,
      limite: Date.now() + ATTENTE_ECHO_MS,
      minuteur: setTimeout(() => this.verifierAttente(true), ATTENTE_ECHO_MS),
    };
    // Un collage de plusieurs lignes : celles qui suivent la première partent
    // avant que le terminal n'ait affiché leur invite, on ne sait pas où elles
    // commencent. Avec les marqueurs OSC 133, chacune est notée à son `C`.
  }

  private oublierLigne(): void {
    liberer(this.debut);
    this.debut = null;
    this.tape = "";
    this.reste = null;
    this.resteVisible = false;
  }

  /** Le shell a-t-il réaffiché, juste avant le curseur, ce qui avait été
   *  tapé pendant la commande précédente ? */
  private resteAffiche(): boolean {
    const reste = this.reste === null ? null : tapeSimple(this.reste)?.trimEnd();
    if (!reste) return this.reste !== null && tapeSimple(this.reste) === null;
    const buf = this.term.buffer.normal;
    const y = this.ligneDuCurseur();
    const debut = this.debutDuGroupe(y);
    let texte = "";
    for (let i = debut; i < y; i++) texte += buf.getLine(i)?.translateToString(false) ?? "";
    texte += buf.getLine(y)?.translateToString(false, 0, buf.cursorX) ?? "";
    return texte.trimEnd().endsWith(reste);
  }

  /** Oublie ce qui a été tapé pendant qu'une commande tournait. */
  private oublierAvance(): void {
    this.avance = "";
    this.oublierFileAvance();
  }

  private oublierFileAvance(): void {
    this.fileAvance = [];
    this.fileApres = [];
    liberer(this.finCommande);
    this.finCommande = null;
    if (this.minuteurAvance !== null) clearTimeout(this.minuteurAvance);
    this.minuteurAvance = null;
  }

  /** Une frappe partie pendant qu'une commande tourne (entre `C` et `D`). */
  private frappeEnAvance(data: string): void {
    // Ctrl+C interrompt la commande, et le terminal distant jette ce qui
    // attendait dans son tampon : rien de ce qui a été tapé ne sera repris.
    if (data === "\x03") {
      this.oublierAvance();
      return;
    }
    let reste = data;
    for (;;) {
      const entree = this.avance === null ? reste.indexOf("\r") : entreeHorsCollage(this.avance, reste);
      if (entree < 0) break;
      const ligne = this.avance === null ? null : tapeSimple(this.avance + reste.slice(0, entree));
      this.fileAvance.push(ligne !== null && ligne.length <= AVANCE_LONGUEUR_MAX ? ligne : null);
      if (this.fileAvance.length > AVANCE_MAX) this.fileAvance.shift();
      this.avance = "";
      reste = reste.slice(entree + 1);
    }
    if (this.avance !== null) this.avance += reste;
    if (this.avance !== null && this.avance.length > AVANCE_LONGUEUR_MAX) this.avance = null;
  }

  /** La commande finit (`D`, ou une invite sans `D`) : le shell reprend la
   *  main, et lit ce qui a été tapé en avance s'il n'a pas été lu avant lui. */
  private finDeCommande(): void {
    // La ligne commencée en avance continue peut-être à l'invite (voir
    // `reste`). Trop longue pour avoir été gardée : une touche qui ne dit
    // rien, la ligne ne se déduira pas des frappes.
    if (this.avance === null) this.reste = "\x1b";
    else if (this.avance !== "") this.reste = this.avance;
    this.avance = "";
    liberer(this.finCommande);
    this.finCommande = null;
    if (this.minuteurAvance !== null) clearTimeout(this.minuteurAvance);
    this.minuteurAvance = null;
    if (this.fileAvance.length === 0) return;
    this.finCommande = this.ici();
    // Le shell lance une ligne tapée en avance dès qu'il reprend la main :
    // passé ce délai sans `C`, un programme l'avait lue (un mot de passe, la
    // réponse à une question), et elle n'a pas à rester en mémoire.
    this.minuteurAvance = setTimeout(() => this.oublierFileAvance(), ATTENTE_ECHO_MS);
  }

  /** Au `C`, sans ligne lue à l'invite : la commande qui part est peut-être
   *  une ligne tapée en avance. Elle l'est si l'écran la montre, en fin de
   *  ligne, depuis la fin de la commande précédente. Les lignes d'avant elle
   *  dans la file ont été lues par le programme qui tournait ; entre deux qui
   *  conviennent, la plus longue (`y` répondu à `rm -i` termine aussi
   *  `python3 app.py`). */
  private noterEnAvance(): void {
    const depart = this.finCommande;
    if (!depart || this.fileAvance.length === 0 || !this.actif()) return this.oublierFileAvance();
    let trouvee = -1;
    let commande = "";
    this.fileAvance.forEach((attendu, i) => {
      const lue = attendu === null ? null : this.retrouver(attendu, depart, null);
      if (lue !== null && lue.length > commande.length) {
        trouvee = i;
        commande = lue;
      }
    });
    if (trouvee < 0) {
      this.compter("avance-non-retrouvee");
      return this.oublierFileAvance();
    }
    // Les lignes tapées après elle attendent leur tour.
    const suivantes = this.fileAvance.slice(trouvee + 1);
    this.oublierFileAvance();
    this.fileAvance = suivantes;
    this.compter("lu-en-avance");
    // Une ligne qui commence par une espace ne laisse pas de trace.
    if (/^\s/.test(commande)) return;
    this.noterLigne(commande);
  }

  private ligneDuCurseur(): number {
    const buf = this.term.buffer.normal;
    return buf.baseY + buf.cursorY;
  }

  private ici(): Depart {
    return { marqueur: this.term.registerMarker(0), x: this.term.buffer.active.cursorX, y: this.ligneDuCurseur() };
  }

  private surOsc133(data: string): void {
    const [genre, ...reste] = data.split(";");
    // La ligne validée attend peut-être encore sa lecture : le marqueur est lu
    // dans la même écriture que ce qui la suit, avant `onWriteParsed`.
    // Un shell qui n'envoie jamais `C` (bash avant 4.4, sans PS0) finit ici la
    // commande d'avant : la ligne tapée en avance n'est réaffichée qu'après, et
    // garde donc son délai.
    if (genre !== "C" && this.attente && !this.enCommande) this.verifierAttente(this.oscComplet);
    // La commande écartée finit à une invite ou à une fin (après la lecture
    // de sa dernière ligne, juste au-dessus), ou à son lancement (plus bas).
    if (genre === "A" || genre === "D") this.ligneEcartee = false;
    // La ligne validée part (`C`) ou le shell rend la main : une Entrée
    // suivante ne valide plus une ligne qui attend derrière elle.
    if (genre !== "D") this.yValidee = null;
    if (genre === "D" && !this.enCommande && this.suite.length > 0) {
      // Une fin sans `C` après des lignes lues : erreur de syntaxe (la
      // commande ne part pas), ou bash qui redessine son invite (PS1 porte
      // `D`) avant d'exécuter un collage de plusieurs lignes, son `C` juste
      // derrière. On ne sait pas encore : le `C` qui suit tranche, sinon la
      // prochaine invite ou la prochaine frappe (voir `conclureSansC`).
      const code = Number.parseInt(reste[0] ?? "", 10);
      this.finSansC = Number.isInteger(code) ? code : null;
      return;
    }
    if (genre === "A" || genre === "B") this.conclureSansC();
    if (genre !== "C" && this.enCommande) this.finDeCommande();
    if (genre === "A") {
      this.enCommande = false;
    } else if (genre === "B") {
      this.enCommande = false;
      // Le repère remplacé est rendu, et aucun n'est posé journal coupé : un
      // serveur qui envoie 100 000 `B` laisserait autant de repères vivants,
      // et chaque ligne sortie de l'historique notifierait tous leurs
      // écouteurs, au point de geler l'interface entière.
      // Si le journal s'allume en cours de ligne, la première frappe retombe
      // sur la position du curseur, comme sans OSC 133.
      liberer(this.invite);
      this.invite = this.actif() ? this.ici() : null;
      // Ce qui a été tapé avant que l'invite ne s'affiche appartient à la ligne
      // qui vient : l'oublier ici ferait noter « ho … » pour « echo … » tapé
      // pendant que le shell démarre.
      liberer(this.debut);
      this.debut = null;
    } else if (genre === "C") {
      this.oscComplet = true;
      // La commande part : si Entrée a été vue, elle attend son écho, qui est
      // revenu puisque le shell l'exécute. Sans Entrée, rien : les marqueurs
      // viennent du serveur, et un serveur hostile qui envoie `B` puis `C`
      // ferait sinon noter un texte que personne n'a tapé.
      if (this.attente) this.verifierAttente(true);
      this.finSansC = undefined;
      // Rien de lu à l'invite : c'est peut-être une ligne tapée en avance
      // qui part. Sinon la file n'a plus d'objet, le shell a lu autre chose.
      // Les lignes validées derrière celle qui part l'attendent : elles
      // deviennent des lignes tapées en avance pour la commande qui démarre.
      const derriere = this.fileApres;
      this.fileApres = [];
      if (this.suite.length === 0 && !this.ligneEcartee) this.noterEnAvance();
      else this.oublierFileAvance();
      if (derriere.length > 0) this.fileAvance = [...this.fileAvance, ...derriere].slice(-AVANCE_MAX);
      this.ligneEcartee = false;
      this.noterSuite();
      liberer(this.invite);
      this.invite = null;
      // Ce qui a été tapé sans Entrée, pendant la commande précédente (une
      // autre ligne d'avance vient d'être lancée avant celle-ci) ou depuis
      // l'invite, la commande déjà partie (liaison lente : le `C` arrive
      // après les frappes suivantes), est tapé en avance pour la commande
      // qui démarre.
      const dejaTape = (this.reste ?? "") + this.tape;
      this.oublierLigne();
      if (!this.enCommande) this.avance = dejaTape;
      this.enCommande = true;
    } else if (genre === "D") {
      this.enCommande = false;
      const code = Number.parseInt(reste[0] ?? "", 10);
      if (this.codeAttendu && Number.isInteger(code)) this.noterCode(code);
      this.codeAttendu = false;
    }
  }

  /** Lit tout de suite la commande dont on attend encore l'écho : avant un
   *  document tiré du journal, la dernière commande partie ne doit pas
   *  rester dans le capteur (`ATTENTE_ECHO_MS`) pendant que le cœur relit la
   *  session. */
  vider(): void {
    this.verifierAttente(true);
    this.conclureSansC();
  }

  /** Les lignes lues, finies sans `C` (`finSansC`) et pas reprises depuis :
   *  la commande n'a pas été lancée comme telle (erreur de syntaxe), elle est
   *  notée avec le code de sa fin. */
  private conclureSansC(): void {
    if (this.finSansC === undefined) return;
    const code = this.finSansC;
    this.finSansC = undefined;
    if (this.suite.length === 0) return;
    this.noterSuite();
    if (code !== null) this.noterCode(code);
    this.codeAttendu = false;
  }

  /** Lit la commande en attente si son écho est revenu, ou si `forcer`. */
  private verifierAttente(forcer: boolean): void {
    const a = this.attente;
    if (!a) return;
    if (!forcer && Date.now() < a.limite && !this.pret(a)) return;
    clearTimeout(a.minuteur);
    this.attente = null;
    this.compter(forcer ? "lectures-forcees" : "lectures");
    if (this.actif()) this.lireEtNoter(a.depart, a.finale, a.attendu, a.yFinale, a.secours);
    else this.compter("lecture-inactif");
    a.finale.dispose();
    liberer(a.depart);
  }

  /** La commande en attente peut-elle être lue ? Quand les frappes donnent
   *  leur ligne, dès qu'elle se lit à l'écran : xterm traite une grosse
   *  écriture par tranches, et ConPTY déplace le curseur (effacement, sauts de
   *  ligne) avant d'y dessiner l'écho ; le curseur sous les repères ne dit
   *  pas que l'écho est là. Sinon, quand le curseur a quitté la
   *  ligne de la commande. Au plus `ATTENTE_ECHO_MS` dans les deux cas. */
  private pret(a: EnAttente): boolean {
    if (a.attendu !== null) return this.retrouverUne(a) !== null;
    return this.echoRevenu(a);
  }

  /** Le curseur a-t-il quitté la ligne (prolongements compris) où se trouvait
   *  la commande quand Entrée est partie ? */
  private echoRevenu(a: EnAttente): boolean {
    if (this.term.buffer.active.type === "alternate") return true;
    if (a.finale.isDisposed) return true;
    const buf = this.term.buffer.normal;
    const curseur = buf.baseY + buf.cursorY;
    return curseur > this.finDuGroupe(a.finale.line);
  }

  /** La dernière ligne du groupe qui commence ou passe par `y` : les lignes
   *  suivantes qui ne sont que son prolongement (`isWrapped`). */
  private finDuGroupe(y: number): number {
    const buf = this.term.buffer.normal;
    let fin = y;
    while (buf.getLine(fin + 1)?.isWrapped) fin++;
    return fin;
  }

  private debutDuGroupe(y: number): number {
    const buf = this.term.buffer.normal;
    let debut = y;
    while (debut > 0 && buf.getLine(debut)?.isWrapped) debut--;
    return debut;
  }

  /** La ligne attendue telle que l'écran la montre : avec ce qui avait été
   *  tapé pendant la commande précédente, sinon sans. */
  private retrouverUne(a: Pick<EnAttente, "attendu" | "secours" | "depart" | "finale" | "yFinale">): string | null {
    if (a.attendu === null) return null;
    const avec = this.retrouver(a.attendu, a.depart, a.finale, a.yFinale);
    if (avec !== null || a.secours === null) return avec;
    return this.retrouver(a.secours, a.depart, a.finale, a.yFinale);
  }

  private lireEtNoter(depart: Depart | null, finale: IMarker, attendu: string | null, yFinale: number, secours: string | null): void {
    // La ligne vide d'un here-doc fait partie de la commande en cours.
    const suiteVide = (secours ?? attendu) === "" && this.suite.length > 0;
    const commande = suiteVide ? "" : attendu !== null ? this.retrouverUne({ attendu, secours, depart, finale, yFinale }) : this.lire(depart, finale);
    this.compter(attendu !== null ? "lu-par-frappes" : "lu-a-l-ecran");
    if (commande === null) this.compter("non-retrouvee");
    if (commande === null) return;
    // La suite d'une commande écartée pour son espace de tête l'est aussi.
    if (this.ligneEcartee && this.oscComplet && !this.enCommande) return;
    // Les lignes suivantes d'une commande commencée gardent leurs espaces de
    // tête (corps d'un here-doc indenté).
    if (this.oscComplet && !this.enCommande && this.suite.length > 0) {
      this.suite.push(commande);
      return;
    }
    // Une ligne qui commence par une espace ne laisse pas de trace : le cœur la
    // refuse aussi, mais elle n'a pas à quitter la page.
    if (/^\s/.test(commande) || commande.trim() === "") {
      // Avec les marqueurs, la ligne peut être la première d'une commande de
      // plusieurs lignes : les suivantes partent avec elle.
      if (this.oscComplet && !this.enCommande && /^\s/.test(commande)) this.ligneEcartee = true;
      return;
    }
    // Avec les marqueurs OSC 133, la commande attend son `C` : c'est peut-être
    // la première ligne d'une commande de plusieurs lignes.
    if (this.oscComplet && !this.enCommande) {
      this.suite.push(commande);
      return;
    }
    this.noterLigne(commande);
  }

  private noterLigne(commande: string): void {
    this.noter(commande, this.cwd);
    this.compter("notees");
    this.codeAttendu = true;
  }

  /** Note les lignes lues depuis l'invite, en une seule commande. */
  private noterSuite(): void {
    if (this.suite.length === 0) return;
    const commande = this.suite.join("\n");
    this.suite = [];
    this.noterLigne(commande);
  }

  /** Des frappes ordinaires donnent leur ligne : on la note si l'écran la
   *  montre, en fin de la ligne où était la commande, et rien sinon.
   *
   *  En fin de ligne plutôt qu'à la colonne de la première frappe : sous
   *  Windows, la session passe par ConPTY, qui redessine l'écran par
   *  positionnements et ne place pas toujours le curseur au bout de l'invite
   *  avant la première frappe. Et rien si l'écran montre autre chose : c'est le
   *  cas d'un secret lu sans écho (`read` après `stty -echo`) dont la commande
   *  écrit sa sortie sur la même ligne, qu'on noterait comme si on l'avait
   *  tapée ; un mot de passe non affiché n'est jamais à l'écran. */
  private retrouver(attendu: string, depart: Depart | null, finale: IMarker | null, yFinale?: number): string | null {
    const voulu = attendu.trimEnd();
    if (voulu.trim() === "") return null;
    // Un collage de plusieurs lignes : chacune doit se lire à l'écran.
    const lignes = voulu.split("\n").map((l) => l.trimEnd());
    const derniere = lignes.at(-1) ?? "";
    const ligne = (m: IMarker | null | undefined, secours: number | undefined) =>
      m && !m.isDisposed && m.line >= 0 ? m.line : secours;
    const reperes = [ligne(finale, yFinale), ligne(depart?.marqueur, depart?.y)]
      .filter((y): y is number => y !== undefined && y >= 0);
    if (reperes.length === 0) return null;
    // On parcourt ce qui s'est affiché depuis la frappe, du premier repère
    // jusqu'au curseur : une commande tapée avant que l'invite ne soit
    // dessinée s'affiche plus bas que ses repères. Sous Windows, ConPTY efface
    // l'écran (ED 2) et redessine l'invite en haut à l'ouverture : les repères
    // posés pendant la connexion pointent sur une ligne vide.
    const buf = this.term.buffer.normal;
    const fin = Math.max(...reperes, buf.baseY + buf.cursorY);
    let y = this.debutDuGroupe(Math.min(...reperes));
    if (lignes.length === 1) {
      for (let groupes = 0; y <= fin && groupes < GROUPES_MAX; groupes++) {
        if (this.texteDuGroupe(y, 0).endsWith(voulu) || this.finitAvecLaSuite(y, fin, voulu)) return voulu;
        y = this.finDuGroupe(y) + 1;
      }
      return null;
    }
    // Plusieurs lignes : toutes à l'écran, dans l'ordre, la dernière comprise.
    let attendue = 0;
    for (let groupes = 0; y <= fin && groupes < GROUPES_MAX && attendue < lignes.length; groupes++) {
      const texte = this.texteDuGroupe(y, 0);
      while (lignes[attendue] === "") attendue++;
      if (attendue < lignes.length && texte.endsWith(lignes[attendue])) attendue++;
      while (lignes[attendue] === "") attendue++;
      y = this.finDuGroupe(y) + 1;
    }
    return attendue === lignes.length && derniere !== "" ? voulu : null;
  }

  /** Le texte de la commande, de la fin de l'invite à la fin de sa ligne. */
  private lire(depart: Depart | null, finale: IMarker | null): string | null {
    const buf = this.term.buffer.normal;
    const valide = (m: IMarker | null | undefined): m is IMarker => !!m && !m.isDisposed && m.line >= 0;
    if (!depart || !valide(depart.marqueur)) {
      // Écran effacé (Ctrl+L) depuis la première frappe : l'invite a été
      // redessinée en haut, à la même colonne.
      if (!depart || !valide(finale)) return null;
      return this.texteDuGroupe(this.debutDuGroupe(finale.line), depart.x);
    }
    let y = depart.marqueur.line;
    // La complétion qui liste ses candidats (double Tab) les affiche sous la
    // ligne puis redessine l'invite et la commande plus bas : la commande est
    // alors dans le groupe où était le curseur à Entrée, à la même colonne.
    if (valide(finale) && this.debutDuGroupe(finale.line) > this.finDuGroupe(y)) {
      y = this.debutDuGroupe(finale.line);
    }
    if (!buf.getLine(y)) return null;
    return this.texteDuGroupe(y, depart.x);
  }

  /** Le groupe `y` prolongé des lignes qui le suivent tant qu'il remplit la
   *  largeur, finit-il par `voulu` ? zsh replie une longue commande à sa façon
   *  (la lettre du bord, une espace, CR puis `CSI K`), et xterm.js oublie
   *  alors que la ligne suivante prolonge la première (l'effacement depuis la
   *  colonne 0 retire `isWrapped`) : une commande plus large que le terminal
   *  ne serait jamais retrouvée. */
  private finitAvecLaSuite(y: number, fin: number, voulu: string): boolean {
    const buf = this.term.buffer.normal;
    let texte = this.texteDuGroupe(y, 0);
    let derniere = this.finDuGroupe(y);
    for (let suites = 0; suites < 8 && derniere < fin; suites++) {
      const bord = buf.getLine(derniere)?.translateToString(false) ?? "";
      if (bord.length < this.term.cols || bord[this.term.cols - 1] === " ") return false;
      texte += this.texteDuGroupe(derniere + 1, 0);
      if (texte.endsWith(voulu)) return true;
      derniere = this.finDuGroupe(derniere + 1);
    }
    return false;
  }

  private texteDuGroupe(y: number, x: number): string {
    const buf = this.term.buffer.normal;
    let texte = buf.getLine(y)?.translateToString(false, x) ?? "";
    let derniere = buf.getLine(y)?.translateToString(false) ?? "";
    let i = y + 1;
    for (let l = buf.getLine(i); l?.isWrapped; l = buf.getLine(++i)) {
      derniere = l.translateToString(false);
      texte += derniere;
    }
    // Une invite à droite (RPROMPT de zsh) reste sur la ligne : du texte collé
    // au bord droit, séparé de la commande par au moins deux espaces.
    if (derniere.length >= this.term.cols && derniere[this.term.cols - 1] !== " ") {
      const m = /^(.*\S)\s{2,}\S.*$/.exec(texte.trimEnd());
      if (m) return m[1];
    }
    return texte.trimEnd();
  }
}
