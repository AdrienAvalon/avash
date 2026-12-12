// @vitest-environment jsdom
// Journal des commandes : le capteur lit la
// ligne à l'écran sur un vrai xterm, sans l'afficher. Le test joue les deux
// côtés : `taper` est ce que l'utilisateur envoie, `afficher` ce que le
// serveur renvoie (écho, invite, sortie).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Terminal } from "@xterm/xterm";
import { ATTENTE_ECHO_MS, CapteurCommandes, estReponseTerminal, tapeSimple } from "./journal-capteur";

let term: Terminal;
let capteur: CapteurCommandes;
let notees: string[];
let repertoires: (string | null)[];
let codes: number[];
let actif: boolean;

/** Ce que le serveur renvoie, écrit dans le terminal. Sous les minuteurs
 *  simulés, xterm n'écrit qu'au minuteur suivant : on le fait avancer. */
async function afficher(texte: string) {
  const ecrit = new Promise<void>((r) => term.write(texte, r));
  if (vi.isFakeTimers()) await vi.advanceTimersByTimeAsync(0);
  await ecrit;
}
/** Laisse passer le délai d'écho du capteur, sans l'attendre réellement. */
async function apresLeDelaiDEcho() {
  await vi.advanceTimersByTimeAsync(ATTENTE_ECHO_MS + 1);
}
const taper = (data: string) => capteur.frappe(data);
/** Une frappe que le serveur renvoie en écho, comme le fait un shell. */
async function taperAvecEcho(texte: string) {
  for (const c of texte) {
    taper(c);
    await afficher(c);
  }
}
const OSC = (corps: string) => `\x1b]133;${corps}\x07`;

function monter(cols = 80) {
  term = new Terminal({ cols, rows: 24, allowProposedApi: true });
  notees = [];
  repertoires = [];
  codes = [];
  actif = true;
  capteur = new CapteurCommandes(term, (c, cwd) => { notees.push(c); repertoires.push(cwd); }, (c) => codes.push(c), () => actif);
}

beforeEach(() => monter());
afterEach(() => {
  capteur.dispose();
  term.dispose();
  vi.useRealTimers();
});

describe("journal des commandes : ce qui est noté", () => {
  it("note la commande telle qu'elle est à l'écran", async () => {
    await afficher("ada@web:~$ ");
    await taperAvecEcho("ls -la /etc");
    taper("\r");
    await afficher("\r\ntotal 0\r\nada@web:~$ ");
    expect(notees).toEqual(["ls -la /etc"]);
  });

  it("ne note jamais un mot de passe tapé à l'invite de sudo", async () => {
    // La garde promise par la conception : le serveur n'affiche pas le mot de
    // passe, il ne peut donc pas entrer dans le journal.
    await afficher("ada@web:~$ ");
    await taperAvecEcho("sudo systemctl restart nginx");
    taper("\r");
    await afficher("\r\n[sudo] Mot de passe de ada : ");
    for (const c of "hunter2") taper(c); // pas d'écho
    taper("\r");
    await afficher("\r\nada@web:~$ ");
    expect(notees).toEqual(["sudo systemctl restart nginx"]);
    expect(notees.join("\n")).not.toContain("hunter2");
  });

  it("note la commande rappelée de l'historique, pas la flèche", async () => {
    await afficher("$ ");
    taper("\x1b[A");
    await afficher("git status"); // le shell redessine la commande rappelée
    taper("\r");
    await afficher("\r\nSur la branche main\r\n$ ");
    expect(notees).toEqual(["git status"]);
  });

  it("note la commande complétée par Tab", async () => {
    await afficher("$ ");
    await taperAvecEcho("cd /et");
    taper("\t");
    await afficher("c/");
    taper("\r");
    await afficher("\r\n$ ");
    expect(notees).toEqual(["cd /etc/"]);
  });

  it("retrouve la commande quand la complétion a listé ses candidats", async () => {
    await afficher("$ ");
    await taperAvecEcho("ls /e");
    taper("\t");
    taper("\t");
    await afficher("\r\netc/  ext/\r\n$ ls /e"); // candidats, puis invite redessinée
    await taperAvecEcho("tc");
    taper("\r");
    await afficher("\r\n$ ");
    expect(notees).toEqual(["ls /etc"]);
  });

  it("attend l'écho sur une liaison lente", async () => {
    await afficher("$ ");
    for (const c of "uptime") taper(c);
    taper("\r"); // Entrée part avant le moindre écho
    expect(notees).toEqual([]);
    await afficher("upt");
    expect(notees).toEqual([]);
    await afficher("ime\r\n 10:00:00 up 3 days\r\n$ ");
    expect(notees).toEqual(["uptime"]);
  });

  it("note entière une commande plus longue que la largeur du terminal", async () => {
    capteur.dispose();
    term.dispose();
    monter(20);
    await afficher("$ ");
    const longue = "echo un-deux-trois-quatre-cinq-six";
    await taperAvecEcho(longue);
    taper("\r");
    await afficher("\r\nun-deux\r\n$ ");
    expect(notees).toEqual([longue]);
  });

  it("laisse de côté l'invite affichée à droite", async () => {
    capteur.dispose();
    term.dispose();
    monter(40);
    await afficher("$ \x1b[35G[main]\x1b[3G"); // RPROMPT de zsh
    await taperAvecEcho("make test");
    taper("\r");
    await afficher("\r\n$ ");
    expect(notees).toEqual(["make test"]);
  });

  it("enchaîne les commandes, chacune à sa ligne", async () => {
    await afficher("$ ");
    await taperAvecEcho("cd /srv");
    taper("\r");
    await afficher("\r\n$ ");
    await taperAvecEcho("ls");
    taper("\r");
    await afficher("\r\napp\r\n$ ");
    expect(notees).toEqual(["cd /srv", "ls"]);
  });
});

describe("journal des commandes : ce qui n'est pas noté", () => {
  it("rien quand le journal est coupé pour l'onglet", async () => {
    actif = false;
    await afficher("$ ");
    await taperAvecEcho("rm -rf build");
    taper("\r");
    await afficher("\r\n$ ");
    expect(notees).toEqual([]);
  });

  it("rien pour une ligne qui commence par une espace", async () => {
    await afficher("$ ");
    await taperAvecEcho(" export SECRET=x");
    taper("\r");
    await afficher("\r\n$ ");
    expect(notees).toEqual([]);
  });

  it("rien pour une ligne vide ou abandonnée par Ctrl+C", async () => {
    await afficher("$ ");
    taper("\r");
    await afficher("\r\n$ ");
    await taperAvecEcho("reboot");
    taper("\x03");
    await afficher("^C\r\n$ ");
    expect(notees).toEqual([]);
  });

  it("rien quand un secret lu sans écho laisse la sortie sur sa ligne", async () => {
    // `stty -echo; read x` : rien ne s'affiche pendant la frappe, et la
    // commande écrit ensuite sa sortie sur la même ligne. Sans la comparaison
    // avec les frappes, cette sortie serait notée comme une commande.
    await afficher("$ ");
    await taperAvecEcho("stty -echo; read x; stty echo; echo lu");
    taper("\r");
    await afficher("\r\n");
    for (const c of "hunter2") taper(c);
    taper("\r");
    await afficher("lu\r\n$ ");
    expect(notees).toEqual(["stty -echo; read x; stty echo; echo lu"]);
  });

  it("retrouve la commande quand le curseur n'était pas au bout de l'invite", async () => {
    // ConPTY (sessions SSH vers Windows) redessine par positionnements : le
    // curseur peut être en colonne 1 à la première frappe, et l'écho arriver
    // par un positionnement absolu.
    await afficher("$ \x1b[1G");
    taper("echo a");
    await afficher("\x1b[3Gecho a");
    taper("\r");
    await afficher("\r\na\r\n$ ");
    expect(notees).toEqual(["echo a"]);
  });

  it("note une commande tapée avant que l'invite ne s'affiche", async () => {
    // La commande part avant que ConPTY n'ait dessiné l'écran ; il l'efface
    // (ED 2), redessine l'invite en haut et l'écho dessous : les repères posés
    // à la frappe pointent alors sur une ligne vide.
    taper("echo journal-ok-1");
    taper("\r");
    await afficher("\u001b[?9001h\u001b[?1004h\u001b[?25l\u001b[2J\u001b[m\u001b[H" + "\r\n".repeat(28)
      + "\u001b[H\u001b]0;C:\\Windows\\system32\\conhost.exe\u0007\u001b[?25h\u001b[?2004h\u001b[32m\r\n"
      + "ada@win \u001b[35mMINGW64 \u001b[33m~\u001b[m\r\n$ \u001b]0;MINGW64:/c/Users/ada\u0007"
      + "echo journal-ok-1\u001b[?2004l\r\njournal-ok-1\r\n\u001b[?2004h\u001b[32m\r\n"
      + "ada@win \u001b[35mMINGW64 \u001b[33m~\u001b[m\r\n$ ");
    expect(notees).toEqual(["echo journal-ok-1"]);
  });

  it("une correction à l'effacement arrière reste une frappe ordinaire", async () => {
    await afficher("$ ");
    await taperAvecEcho("lss");
    taper("\x7f");
    await afficher("\b \b");
    await taperAvecEcho(" -l");
    taper("\r");
    await afficher("\r\n$ ");
    expect(notees).toEqual(["ls -l"]);
  });

  it("rien de ce qui est tapé en plein écran", async () => {
    await afficher("$ ");
    await taperAvecEcho("vim notes");
    taper("\r");
    await afficher("\r\n\x1b[?1049h"); // vim passe au tampon alternatif
    await taperAvecEcho("iBonjour");
    taper("\x1b");
    await taperAvecEcho(":wq");
    taper("\r");
    await afficher("\x1b[?1049l$ ");
    expect(notees).toEqual(["vim notes"]);
  });

  it("ne prend pas une réponse du terminal pour une frappe", () => {
    for (const r of ["\x1b[12;40R", "\x1b[?1;2c", "\x1b[0n", "\x1b[I", "\x1b[O", "\x1b[<0;10;5M", "\x1b]11;rgb:0000/0000/0000\x07"]) {
      expect(estReponseTerminal(r), JSON.stringify(r)).toBe(true);
    }
    for (const f of ["a", "\x1b[A", "\x1b[1;5C", "\r", "\t", "\x7f"]) {
      expect(estReponseTerminal(f), JSON.stringify(f)).toBe(false);
    }
  });
});

describe("journal des commandes : marqueurs OSC 133", () => {
  it("note à C, une seule fois, et rattache le code de D", async () => {
    await afficher(`${OSC("A")}ada@web:~$ ${OSC("B")}`);
    await taperAvecEcho("make deploy");
    taper("\r");
    await afficher(`\r\n${OSC("C")}Confirmer ? `);
    // Ce qu'on répond au programme qui tourne ne va pas au shell.
    await taperAvecEcho("oui");
    taper("\r");
    await afficher(`\r\nerreur\r\n${OSC("D;2")}${OSC("A")}ada@web:~$ ${OSC("B")}`);
    expect(notees).toEqual(["make deploy"]);
    expect(codes).toEqual([2]);
  });

  it("un code sans commande notée n'est pas transmis", async () => {
    await afficher(`${OSC("A")}$ ${OSC("B")}`);
    taper("\r");
    await afficher(`\r\n${OSC("C")}${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual([]);
    expect(codes).toEqual([]);
  });

  it("un serveur qui envoie B puis C ne fait rien noter que personne n'a tapé", async () => {
    // Les marqueurs viennent du serveur, qui ne doit pas pouvoir faire noter
    // n'importe quel texte de son écran.
    await afficher(`${OSC("A")}$ ${OSC("B")}rm -rf / --no-preserve-root\r\n${OSC("C")}`);
    await afficher(`${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual([]);
    expect(codes).toEqual([]);
  });

  it("garde ce qui a été tapé avant que l'invite ne s'affiche", async () => {
    // « echo » tapé pendant que fish démarre : le marqueur B ne doit pas
    // effacer les premières frappes (noté « ho »).
    taper("e");
    taper("c");
    await afficher(`${OSC("A")}$ ${OSC("B")}ec`);
    await taperAvecEcho("ho x");
    taper("\r");
    await afficher(`\r\n${OSC("C")}x\r\n${OSC("D;0")}`);
    expect(notees).toEqual(["echo x"]);
  });

  it("pas de mot de passe non plus avec les marqueurs", async () => {
    await afficher(`${OSC("A")}$ ${OSC("B")}`);
    await taperAvecEcho("sudo -v");
    taper("\r");
    await afficher(`\r\n${OSC("C")}[sudo] password for ada: `);
    for (const c of "hunter2") taper(c);
    taper("\r");
    await afficher(`\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["sudo -v"]);
    expect(codes).toEqual([0]);
  });
});

// Corpus des commandes de base : chaque ligne d'un
// here-doc, d'une suite par `\` ou d'un collage devenait une commande.
describe("journal des commandes : commandes de plusieurs lignes", () => {
  /** Une première commande lance l'intégration (le premier `C` vu). */
  async function amorcer() {
    await afficher(`${OSC("A")}$ ${OSC("B")}`);
    await taperAvecEcho("true");
    taper("\r");
    await afficher(`\r\n${OSC("C")}${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
  }

  it("un here-doc est une seule commande, notée à son C avec toutes ses lignes", async () => {
    await amorcer();
    await taperAvecEcho("cat <<FIN");
    taper("\r");
    await afficher("\r\n> ");
    await taperAvecEcho("  ligne indentée");
    taper("\r");
    await afficher("\r\n> ");
    taper("\r");
    await afficher("\r\n> ");
    await taperAvecEcho("FIN");
    taper("\r");
    expect(notees).toEqual(["true"]);
    await afficher(`\r\n${OSC("C")}  ligne indentée\r\n\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true", "cat <<FIN\n  ligne indentée\n\nFIN"]);
    expect(codes).toEqual([0, 0]);
  });

  // Une première ligne écartée pour son espace de tête (comme
  // `HISTCONTROL=ignorespace`) écarte aussi les lignes suivantes de la même
  // commande.
  it("une commande de plusieurs lignes qui commence par une espace n'est pas notée du tout", async () => {
    await amorcer();
    await taperAvecEcho(" mysql -u ada \\");
    taper("\r");
    await afficher("\r\n> ");
    await taperAvecEcho("suite-cachee");
    taper("\r");
    await afficher(`\r\n${OSC("C")}ok\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true"]);
    // La suivante est notée à nouveau.
    await taperAvecEcho("echo apres");
    taper("\r");
    await afficher(`\r\n${OSC("C")}apres\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true", "echo apres"]);
  });

  it("une ligne écartée pour son espace est oubliée à Ctrl+C, à l'invite et à la fin sans C", async () => {
    for (const fin of ["\x03", "A", "D"]) {
      capteur.dispose();
      term.dispose();
      monter();
      await amorcer();
      await taperAvecEcho(" echo cache \\");
      taper("\r");
      await afficher("\r\n> ");
      if (fin === "\x03") {
        taper("\x03");
        await afficher(`^C\r\n${OSC("D;130")}${OSC("A")}$ ${OSC("B")}`);
      } else if (fin === "A") {
        await afficher(`\r\n${OSC("A")}$ ${OSC("B")}`);
      } else {
        await afficher(`\r\n${OSC("D;2")}${OSC("A")}$ ${OSC("B")}`);
      }
      await taperAvecEcho("echo vue");
      taper("\r");
      await afficher(`\r\n${OSC("C")}vue\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
      expect(notees, fin).toEqual(["true", "echo vue"]);
    }
  });

  it("Ctrl+C à l'invite de suite abandonne toute la commande", async () => {
    await amorcer();
    await taperAvecEcho("echo debut \\");
    taper("\r");
    await afficher("\r\n> ");
    await taperAvecEcho("sui");
    taper("\x03");
    await afficher(`^C\r\n${OSC("D;130")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true"]);
    expect(codes).toEqual([0]);
  });

  it("une commande lue sans C (erreur de syntaxe) est notée à l'invite suivante, avec son code", async () => {
    await amorcer();
    await taperAvecEcho("echo )");
    taper("\r");
    await afficher(`\r\nbash: syntax error near unexpected token ')'\r\n${OSC("D;2")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true", "echo )"]);
    expect(codes).toEqual([0, 2]);
  });

  it("un collage encadré de plusieurs lignes part entier à l'Entrée qui suit", async () => {
    await amorcer();
    taper("\x1b[200~echo un\recho deux\r\x1b[201~");
    await afficher("echo un\r\necho deux\r\n");
    taper("\r");
    await afficher(`\r\n${OSC("C")}un\r\ndeux\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true", "echo un\necho deux"]);
  });

  it("une commande plus large que le terminal, repliée par zsh, est notée entière", async () => {
    // zsh replie par « lettre du bord, espace, CR, CSI K » : l'effacement
    // depuis la colonne 0 retire `isWrapped` à la ligne suivante, et la
    // commande ne serait pas retrouvée.
    monter(20);
    await amorcer();
    const longue = "echo abcdefghijklmnopqrstuvwxyz";
    for (const [i, c] of [...longue].entries()) {
      taper(c);
      // « $ » plus 18 lettres : la ligne de 20 colonnes est pleine.
      await afficher(i === 17 ? `${c} \r\x1b[K` : c);
    }
    taper("\r");
    await afficher(`\r\n${OSC("C")}abcdefghijklmnopqrstuvwxyz\r\n${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true", longue]);
  });

  it("un collage encadré n'est pas noté si l'écran ne montre pas toutes ses lignes", async () => {
    await amorcer();
    taper("\x1b[200~echo un\recho deux\x1b[201~");
    await afficher("echo un");
    taper("\r");
    await afficher(`\r\n${OSC("C")}${OSC("D;0")}${OSC("A")}$ ${OSC("B")}`);
    expect(notees).toEqual(["true"]);
  });
});

describe("journal des commandes : commandes tapées en avance (OSC 133)", () => {
  // `sleep 3; echo termine` Entrée puis, pendant l'attente, `echo avance`
  // Entrée : une frappe partie entre `C` et `D` doit être notée. Le terminal
  // écrit l'écho brut pendant que la commande tourne ; le shell réaffiche la
  // ligne à son invite quand il la reprend, puis envoie `C`. Les octets sont
  // ceux de bash (`rejeux/avance-bash.json`).
  const INVITE = `${OSC("D;0")}ada:~$ `;
  /** Lance une commande à l'invite, et la laisse tourner. */
  async function lancer(commande: string) {
    await afficher(INVITE);
    await taperAvecEcho(commande);
    taper("\r");
    await afficher(`\r\n${OSC("C")}`);
  }

  it("note la commande tapée pendant que la précédente tourne, à son C, avec son code", async () => {
    await lancer("sleep 3; echo termine");
    await taperAvecEcho("echo avance");
    taper("\r");
    await afficher(`\r\ntermine\r\n${INVITE}echo avance\r\n${OSC("C")}avance\r\n${INVITE}`);
    expect(notees).toEqual(["sleep 3; echo termine", "echo avance"]);
    expect(codes).toEqual([0, 0]);
  });

  it("note deux commandes d'avance, chacune à son C, même écrites d'un bloc", async () => {
    await lancer("sleep 3");
    await taperAvecEcho("echo un");
    taper("\r");
    await afficher("\r\n");
    await taperAvecEcho("echo deux");
    taper("\r");
    await afficher(`\r\n${INVITE}echo un\r\n${OSC("C")}un\r\n${INVITE}echo deux\r\n${OSC("C")}deux\r\n${INVITE}`);
    expect(notees).toEqual(["sleep 3", "echo un", "echo deux"]);
    expect(codes).toEqual([0, 0, 0]);
  });

  it("la ligne commencée en avance et finie à l'invite est notée entière", async () => {
    await lancer("sleep 3");
    await taperAvecEcho("echo de");
    await afficher(`\r\n${INVITE}echo de`);
    await taperAvecEcho("ux");
    taper("\r");
    await afficher(`\r\n${OSC("C")}deux\r\n${INVITE}`);
    expect(notees).toEqual(["sleep 3", "echo deux"]);
  });

  it("le mot de passe tapé à sudo n'est pas noté, la ligne tapée en avance derrière lui l'est", async () => {
    await lancer("sudo sleep 2");
    await afficher("[sudo] password for ada: ");
    for (const c of "hunter2") taper(c); // pas d'écho
    taper("\r");
    await afficher("\r\n");
    await taperAvecEcho("echo apres");
    taper("\r");
    await afficher(`\r\n${INVITE}echo apres\r\n${OSC("C")}apres\r\n${INVITE}`);
    expect(notees).toEqual(["sudo sleep 2", "echo apres"]);
    expect(notees.join("\n")).not.toContain("hunter2");
  });

  it("une réponse tapée avec écho à un programme n'est pas une commande", async () => {
    // L'écho brut de la réponse est à l'écran, mais avant la fin de la
    // commande : le shell ne l'a pas reprise, elle n'est cherchée qu'après.
    await lancer("./installer.sh");
    await afficher("Nom de la base : ");
    await taperAvecEcho("inventaire");
    taper("\r");
    await afficher(`\r\nfait\r\n${INVITE}`);
    await taperAvecEcho("ls");
    taper("\r");
    await afficher(`\r\n${OSC("C")}a b\r\n${INVITE}`);
    expect(notees).toEqual(["./installer.sh", "ls"]);
  });

  it("entre la réponse d'une lettre et la commande d'avance qui finit par elle, note la commande", async () => {
    // `y` répondu à `rm -i`, puis `python3 app.py` tapé en avance : les deux
    // lignes « finissent » ce que l'écran montre, seule la seconde est lancée.
    await lancer("rm -i a; sleep 2");
    await afficher("rm: remove 'a'? ");
    await taperAvecEcho("y");
    taper("\r");
    await afficher("\r\n");
    await taperAvecEcho("python3 app.py");
    taper("\r");
    await afficher(`\r\n${INVITE}python3 app.py\r\n${OSC("C")}ok\r\n${INVITE}`);
    expect(notees).toEqual(["rm -i a; sleep 2", "python3 app.py"]);
  });

  it("un secret tapé sans écho n'est pas noté quand le serveur l'affiche plus tard avec un C", async () => {
    // Passé le délai d'écho après la fin de la commande, ce qui a été tapé
    // pour elle est oublié : un serveur ne le fait plus noter en l'affichant.
    vi.useFakeTimers();
    await lancer("./coffre.sh");
    for (const c of "hunter2") taper(c);
    taper("\r");
    await afficher(`\r\n${INVITE}`);
    await apresLeDelaiDEcho();
    await afficher(`hunter2\r\n${OSC("C")}x\r\n${INVITE}`);
    expect(notees).toEqual(["./coffre.sh"]);
  });

  it("Ctrl+C pendant la commande jette ce qui a été tapé en avance", async () => {
    await lancer("sleep 30");
    await taperAvecEcho("echo jetee");
    taper("\r");
    taper("\x03");
    // Un shell qui afficherait quand même la ligne : elle n'est plus attendue.
    await afficher(`^C\r\n${OSC("D;130")}ada:~$ echo jetee\r\n${OSC("C")}`);
    expect(notees).toEqual(["sleep 30"]);
  });

  it("une ligne d'avance qui commence par une espace ne laisse pas de trace", async () => {
    await lancer("sleep 3");
    await taperAvecEcho(" echo discret");
    taper("\r");
    await afficher(`\r\n${INVITE} echo discret\r\n${OSC("C")}discret\r\n${INVITE}`);
    expect(notees).toEqual(["sleep 3"]);
  });

  it("ce qui est tapé dans une application plein écran n'est pas repris", async () => {
    await lancer("vim notes");
    await afficher("\x1b[?1049h");
    for (const c of ":q") taper(c);
    taper("\r");
    await afficher(`\x1b[?1049l${INVITE}:q\r\n${OSC("C")}`);
    expect(notees).toEqual(["vim notes"]);
  });

  it("la touche lue par le programme n'est pas le début de la commande suivante", async () => {
    // Corpus des commandes de base : le `q` qui quitte `top` (sans écran alterné),
    // puis `echo fin` à l'invite. Le shell n'a pas réaffiché `q`.
    await lancer("top");
    taper("q");
    await afficher(`\r\n${INVITE}`);
    await taperAvecEcho("echo fin");
    taper("\r");
    await afficher(`\r\n${OSC("C")}fin\r\n${INVITE}`);
    expect(notees).toEqual(["top", "echo fin"]);
  });

  it("après la touche lue par le programme, la commande rappelée de l'historique est lue à l'écran", async () => {
    await lancer("top");
    taper("q");
    await afficher(`\r\n${INVITE}`);
    taper("\x1b[A");
    await afficher("git status");
    taper("\r");
    await afficher(`\r\n${OSC("C")}propre\r\n${INVITE}`);
    expect(notees).toEqual(["top", "git status"]);
  });

  it("une ligne d'avance éditée aux flèches n'est pas notée à moitié", async () => {
    // Sans `B`, on ne sait pas où finit l'invite : la ligne n'est pas lue à
    // l'écran. Le document signale la commande lancée sans relevé.
    await lancer("sleep 3");
    await taperAvecEcho("echo de");
    await afficher(`\r\n${INVITE}echo de`);
    taper("\x1b[D");
    await taperAvecEcho("ux");
    taper("\r");
    await afficher(`\r\n${OSC("C")}duxe\r\n${INVITE}`);
    expect(notees).toEqual(["sleep 3"]);
    expect(capteur.diagnostic.compteurs["avance-illisible"]).toBe(1);
  });
});

describe("journal des commandes : frappes ordinaires", () => {
  it("déduit la ligne des caractères tapés, effacements et collage compris", () => {
    expect(tapeSimple("ls -la")).toBe("ls -la");
    expect(tapeSimple("lss\x7f -l")).toBe("ls -l");
    expect(tapeSimple("\x1b[200~git pull\x1b[201~")).toBe("git pull");
    expect(tapeSimple("é\x7fe")).toBe("e");
  });

  it("renonce dès qu'une touche d'édition s'en mêle", () => {
    expect(tapeSimple("\x1b[A")).toBeNull();
    expect(tapeSimple("cd /et\t")).toBeNull();
    expect(tapeSimple("ls\x15pwd")).toBeNull(); // Ctrl+U
  });
});

// Chaque `OSC 133;B` pose un repère xterm qui doit être libéré, journal coupé
// compris : 100 000 `B` d'une sortie hostile gèleraient l'interface.
describe("journal des commandes : les repères OSC 133 sont rendus", () => {
  /** Les repères vivants du tampon normal (interne à xterm 6). */
  const reperesVivants = () =>
    (term as unknown as { _core: { buffers: { normal: { markers: unknown[] } } } })._core.buffers.normal.markers.length;

  it("cent mille OSC 133;B ne laissent qu'un repère vivant", async () => {
    await afficher(OSC("B").repeat(100_000));
    expect(reperesVivants()).toBeLessThanOrEqual(1);
  });

  it("journal coupé, une invite OSC 133 ne pose aucun repère", async () => {
    actif = false;
    await afficher(`${OSC("A")}$ ${OSC("B")}`);
    expect(reperesVivants()).toBe(0);
  });

  it("une commande lue ne laisse aucun repère derrière elle", async () => {
    await afficher(`${OSC("A")}$ ${OSC("B")}`);
    await taperAvecEcho("ls");
    taper("\r");
    await afficher(`\r\n${OSC("C")}a b\r\n${OSC("D;0")}${OSC("A")}$ `);
    expect(notees).toEqual(["ls"]);
    expect(reperesVivants()).toBe(0);
  });

  it("des lignes tapées en avance ne laissent aucun repère, reprises ou non", async () => {
    // Un repère est posé à la fin de la commande quand des
    // lignes d'avance attendent ; il est rendu au `C`, au délai, ou avec le
    // capteur.
    await afficher(`${OSC("D;0")}$ `);
    await taperAvecEcho("sleep 3");
    taper("\r");
    await afficher(`\r\n${OSC("C")}`);
    await taperAvecEcho("echo un");
    taper("\r");
    await afficher(`\r\n${OSC("D;0")}$ echo un\r\n${OSC("C")}un\r\n${OSC("D;0")}$ `);
    expect(notees).toEqual(["sleep 3", "echo un"]);
    expect(reperesVivants()).toBe(0);
    await taperAvecEcho("cat");
    taper("\r");
    await afficher(`\r\n${OSC("C")}`);
    await taperAvecEcho("lue par cat");
    taper("\r");
    await afficher(`\r\nlue par cat\r\n${OSC("D;0")}$ `);
    expect(reperesVivants()).toBe(1);
    capteur.dispose();
    expect(reperesVivants()).toBe(0);
  });

  it("libérer le capteur rend ses repères et arrête son minuteur", async () => {
    vi.useFakeTimers();
    await afficher(`${OSC("A")}$ ${OSC("B")}`);
    await taperAvecEcho("echo");
    taper("\r"); // écho de fin de ligne jamais revenu : la lecture attend
    capteur.dispose();
    expect(reperesVivants()).toBe(0);
    await apresLeDelaiDEcho();
    expect(notees).toEqual([]);
  });
});

// Journal coupé, la forme des frappes (un « x » par caractère) n'est pas
// retenue : `window.__journalDiagnostic` trahirait la longueur d'un mot de
// passe tapé à `sudo`.
describe("journal des commandes : diagnostic", () => {
  it("journal coupé : aucune forme de frappe retenue", () => {
    actif = false;
    for (const c of "hunter2\r") taper(c);
    expect(capteur.diagnostic.formes).toEqual([]);
    expect(capteur.diagnostic.compteurs.inactif).toBe(8);
  });

  it("journal allumé : la forme reste, jamais le contenu", () => {
    taper("ab");
    expect(capteur.diagnostic.formes).toEqual(['"xx"']);
  });
});

describe("journal de session : répertoire courant (OSC 7)", () => {
  const OSC7 = (url: string) => `\x1b]7;${url}\x07`;

  async function passerCommande(cmd: string) {
    await taperAvecEcho(cmd);
    taper("\r");
    await afficher("\r\n$ ");
  }

  it("joint le répertoire annoncé par OSC 7, décodé", async () => {
    await afficher(`${OSC7("file://web01/home/ada/mes%20projets/%C3%A9t%C3%A9")}$ `);
    await passerCommande("ls");
    expect(notees).toEqual(["ls"]);
    expect(repertoires).toEqual(["/home/ada/mes projets/été"]);
  });

  it("suit les changements de répertoire", async () => {
    await afficher(`${OSC7("file://h/a")}$ `);
    await passerCommande("cd /b");
    await afficher(`${OSC7("file://h/b")}$ `);
    await passerCommande("pwd");
    expect(repertoires).toEqual(["/a", "/b"]);
  });

  it("sans OSC 7, le répertoire est inconnu", async () => {
    await afficher("$ ");
    await passerCommande("ls");
    expect(repertoires).toEqual([null]);
  });

  it("ignore une URL qui n'est pas file:// ou dont le chemin est illisible", async () => {
    await afficher(`${OSC7("http://h/etc")}${OSC7("file://h/%E0%A4%A")}${OSC7("file://h/a%00b")}$ `);
    await passerCommande("ls");
    expect(repertoires).toEqual([null]);
  });

  it("l'URL sans hôte (file:///chemin) est comprise", async () => {
    await afficher(`${OSC7("file:///var/log")}$ `);
    await passerCommande("ls");
    expect(repertoires).toEqual(["/var/log"]);
  });
});

describe("journal des commandes : seconde ligne validée avant le C de la première (OSC 133)", () => {
  // Liaison lente : `make` Entrée, puis une seconde ligne et Entrée, avant
  // que l'écho du premier ne revienne. Le shell lance le premier, finit,
  // réaffiche la seconde ligne à son invite, puis la lance. Une commande
  // passée avant installe les marqueurs.
  const INVITE = `${OSC("A")}ada:~$ ${OSC("B")}`;
  async function premiere() {
    await afficher(INVITE);
    await taperAvecEcho("true");
    taper("\r");
    await afficher(`\r\n${OSC("C")}${OSC("D;0")}${INVITE}`);
  }

  it("deux fois la même commande donne deux commandes, chacune avec son code", async () => {
    await premiere();
    for (const c of "make\rmake\r") taper(c);
    await afficher(`make\r\n${OSC("C")}erreur\r\n${OSC("D;2")}${INVITE}make\r\n${OSC("C")}fait\r\n${OSC("D;0")}${INVITE}`);
    expect(notees).toEqual(["true", "make", "make"]);
    expect(codes).toEqual([0, 2, 0]);
  });

  it("une seconde commande différente est notée avec son code", async () => {
    await premiere();
    for (const c of "make\rmake test\r") taper(c);
    await afficher(`make\r\n${OSC("C")}erreur\r\n${OSC("D;2")}${INVITE}make test\r\n${OSC("C")}fait\r\n${OSC("D;0")}${INVITE}`);
    expect(notees).toEqual(["true", "make", "make test"]);
    expect(codes).toEqual([0, 2, 0]);
  });

  it("l'écho de la première revenu entre les deux Entrées ne change rien", async () => {
    await premiere();
    for (const c of "make") taper(c);
    taper("\r");
    await afficher("make");
    for (const c of "make test") taper(c);
    taper("\r");
    await afficher(`\r\n${OSC("C")}erreur\r\n${OSC("D;2")}${INVITE}make test\r\n${OSC("C")}fait\r\n${OSC("D;0")}${INVITE}`);
    expect(notees).toEqual(["true", "make", "make test"]);
    expect(codes).toEqual([0, 2, 0]);
  });

  it("une seconde ligne rappelée de l'historique n'est notée ni de travers ni avec un autre code", async () => {
    await premiere();
    for (const c of "make\r") taper(c);
    taper("\x1b[A");
    taper("\r");
    await afficher(`make\r\n${OSC("C")}erreur\r\n${OSC("D;2")}${INVITE}make\r\n${OSC("C")}fait\r\n${OSC("D;0")}${INVITE}`);
    expect(notees.slice(0, 2)).toEqual(["true", "make"]);
    expect(notees.slice(2).every((n) => n === "make")).toBe(true);
    expect(codes.slice(0, 2)).toEqual([0, 2]);
    expect(codes.length).toBe(notees.length);
  });
});
