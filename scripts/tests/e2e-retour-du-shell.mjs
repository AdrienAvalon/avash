// Contrôle de la reconnaissance « le shell a rendu la main » des scénarios
// de bout en bout (e2e/specs/retour-shell.js), sur les formes connues.
//
// Les scénarios de journal-doc.spec.js attendent le retour de l'invite avant
// de taper la ligne suivante. L'invite de cmd.exe derrière OpenSSH Server
// porte un préfixe `utilisateur@machine ` qu'une reconnaissance naïve ignore.
// Les formes sont donc fixées ici :
//
// - Windows : la forme de cmd.exe derrière OpenSSH Server sur un exécuteur
//   GitHub (compte et machine neutres) ;
// - bash, zsh, fish 4 : formes reconstituées d'après la sortie brute de ces
//   shells (extraits, locale C.UTF-8, compte et machine neutres) ;
// - fish 3 (Ubuntu 24.04, sans OSC 133) et PowerShell : formes déduites de
//   l'invite par défaut.
import test from "node:test";
import assert from "node:assert/strict";
import { aRenduLaMain, estUneInvite, lignesDe } from "../../e2e/specs/retour-shell.js";

test("les invites Windows, avec ou sans PS, avec ou sans utilisateur@machine", () => {
  for (const invite of [
    "runneradmin@runnervm1234 C:\\Users\\runneradmin>", // cmd.exe par SSH
    "runneradmin@runnervm1234 C:\\Windows>",
    "C:\\Windows>",
    "C:\\>",
    "PS C:\\Windows>",
    "PS C:\\Users\\runneradmin>",
    "runneradmin@runnervm1234 PS C:\\Users\\runneradmin>",
    "alice01@WIN-ALICE012345 D:\\a\\avash avec espace>",
  ]) assert.ok(estUneInvite(invite), invite);
});

test("les invites de fish sans OSC 133", () => {
  for (const invite of [
    "runner@runnervm1234 ~>",
    "runner@runnervm1234 /v/log>",
    "alice@localhost /v/log [127]>", // fish 4, même invite par défaut
    "runner@runnervm5678 ~ [0|1]>", // fish 3, tube dont un maillon échoue
    "root@hote /e/ssh#",
  ]) assert.ok(estUneInvite(invite), invite);
});

test("ce qui n'est pas une invite seule", () => {
  for (const ligne of [
    "",
    "pret",
    "echo pret",
    "win.ini",
    "30",
    "PS C:\\Windows> ehco juste-1700000000000", // invite et écho : la frappe est en cours
    "runneradmin@runnervm1234 C:\\Users\\runneradmin>echo pret",
    "runner@runnervm1234 /v/log> ehco juste",
    "Password: ****",
    "+ ehco juste-1700000000000",
    "Command 'ehco' not found, did you mean:",
    "64 bytes from 127.0.0.1: icmp_seq=1 ttl=64 time=0.028 ms",
    "<html>",
  ]) assert.ok(!estUneInvite(ligne), ligne);
});

test("cmd.exe derrière OpenSSH Server : la sortie d'un exécuteur", () => {
  // Ce que le terminal montre quand l'invite Windows n'est pas reconnue.
  const montre = ["echo pret", "pret", "runneradmin@runnervm1234 C:\\Users\\runneradmin>"];
  assert.ok(aRenduLaMain(montre.join("\r\n")));
  // ConPTY pose l'invite par un positionnement en colonne 1.
  assert.ok(aRenduLaMain(`echo pret\r\npret\r\n\x1b[?25l\x1b[12;1H${montre[2]}\x1b[?25h`));
  assert.ok(!aRenduLaMain("echo pret"));
  assert.ok(!aRenduLaMain("echo pret\r\npret\r\n"));
});

test("PowerShell : ni l'écho coloré ni l'erreur en cours ne valent retour", () => {
  const echo = "\x1b[?25l\x1b[93mehco\x1b[m \x1b[37mjuste-1700\x1b[?25h\x1b[m\x1b[?25l\x1b[93m\x1b[30;16Hehco\x1b[m \x1b[37mjuste-1700000000000\x1b[?25h";
  const erreur = "\x1b[m\r\n\x1b[91mehco : The term 'ehco' is not recognized as the name of a cmdlet\r\nAt line:1 char:1\r\n+ ehco juste-1700000000000\r\n    + FullyQualifiedErrorId : CommandNotFoundException\r\n\x1b[m\r\n";
  assert.ok(!aRenduLaMain(echo), "le silence qui précède l'erreur");
  assert.ok(!aRenduLaMain(echo + "\x1b[m\r\n"));
  assert.ok(!aRenduLaMain(echo + erreur));
  assert.ok(aRenduLaMain(echo + erreur + "PS C:\\Windows> "));
  assert.ok(aRenduLaMain(echo + erreur + "\x1b]0;Windows PowerShell\x07PS C:\\Windows> "));
  // Toute la ligne repeinte depuis la colonne 1 pendant la frappe suivante.
  assert.ok(!aRenduLaMain(echo + erreur + "\x1b[30;1HPS C:\\Windows> echo ju"));
});

test("zsh préparé : la fin de commande annoncée (forme reconstituée)", () => {
  const frappe = "s\x08sleep 3; echo termine\x1b[?2004l\r\r\n\x1b]133;C\x07";
  const enAvance = "echo avance-1700000000001\r\n";
  const fin = "termine\r\n\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m          \r \r\x1b]133;D;0\x07\r\x1b[0m\x1b[27m\x1b[24m\x1b[J> \x1b[K\x1b[?2004h";
  assert.ok(!aRenduLaMain(frappe));
  assert.ok(!aRenduLaMain(frappe + enAvance), "l'écho du noyau d'une ligne tapée en avance");
  assert.ok(aRenduLaMain(frappe + fin));
});

test("bash préparé : la fin de commande annoncée (forme reconstituée)", () => {
  const frappe = "ping -c 6 -i 0.5 127.0.0.1\r\n\x1b[?2004l\r\x1b]133;C\x07PING 127.0.0.1 (127.0.0.1) 56(84) bytes of data.\r\n";
  const fin = "rtt min/avg/max/mdev = 0.019/0.028/0.034/0.004 ms\r\n\x1b]0;alice@localhost:~home/alice\x07\x1b[?2004h\x1b]133;D;0\x07> ";
  assert.ok(!aRenduLaMain(frappe));
  assert.ok(aRenduLaMain(frappe + fin));
});

test("fish 4 : la commande introuvable, puis la fin annoncée (forme reconstituée)", () => {
  const frappe = "\r\x1b[26Chco\x1b[K\r\x1b[29C \r\x1b[30Cjuste-1700000000002\r\x1b[49C\x1b[?2004l\x1b[?2031l\x1b[>4;0m\x1b>\r\n\x1b[m\x1b]133;C;cmdline_url=ehco%20juste-1700000000002\x1b\\\x1b]0;[localhost] ehco juste-170000000 /v/log\x1b\\\x1b[m\r";
  const fin = "introuvable\r\n\x1b]133;D;127\x1b\\\x1b[?25h\x1b[2m⏎\x1b[m      \r⏎ \r\x1b[K\x1b]0;[localhost] /v/log\x1b\\\x1b[m\x1b]133;A;click_events=1\x1b\\alice\x1b[m@localhost\x1b[m /v/log\x1b[m\x1b[m \x1b[m[\x1b[1m127\x1b[m]\x1b[m\x1b[m> \x1b]133;B\x1b\\\x1b[K";
  assert.ok(!aRenduLaMain(frappe), "le silence pendant la recherche de la commande");
  assert.ok(aRenduLaMain(frappe + fin));
  // fish 4 annonce la fin de la commande, puis interroge le terminal avant
  // de dessiner son invite : tant qu'elle n'est pas finie (133 ; B), il n'a
  // pas rendu la main.
  const jusquAuxQuestions = frappe + "introuvable\r\n\x1b]133;D;127\x1b\\\x1b[?25h\x1b]11;?\x1b\\\x1b[6n\x1b[0c";
  assert.ok(!aRenduLaMain(jusquAuxQuestions), "fin de commande annoncée, invite pas encore dessinée");
  assert.ok(!aRenduLaMain(jusquAuxQuestions + "\x1b]133;A;click_events=1\x1b\\alice@localhost /v/log> "));
  assert.ok(aRenduLaMain(jusquAuxQuestions + "\x1b]133;A;click_events=1\x1b\\alice@localhost /v/log> \x1b]133;B\x1b\\"));
  // La même invite, sans les marqueurs (fish 3) : reconnue à sa forme.
  // eslint-disable-next-line no-control-regex
  const sansMarqueurs = (t) => t.replace(/\x1b\]133;[^\x07\x1b]*(\x07|\x1b\\)/g, "");
  assert.ok(!aRenduLaMain(sansMarqueurs(frappe)));
  assert.ok(!aRenduLaMain(sansMarqueurs(frappe) + "Command 'ehco' not found, did you mean:\r\n"));
  assert.ok(aRenduLaMain(sansMarqueurs(frappe + fin)));
  assert.equal(lignesDe(sansMarqueurs(frappe + fin)).filter((l) => l !== "").at(-1), "alice@localhost /v/log [127]>");
});

test("fish 4.0 : fin annoncée, invite sans marqueur de fin (forme relevée sous Debian 13)", () => {
  // fish 4.0 écrit 133 ; A, C et D, jamais 133 ; B, et n'interroge pas le
  // terminal : l'invite dessinée après la fin de commande suffit.
  const frappe = "echo \x1b[36msalut\x1b[30m\x1b(B\x1b[m\r\x1b[32C\r\n\x1b[30m\x1b(B\x1b[m\x1b]133;C;cmdline_url=echo%20salut\x07\x1b[?2004l\x1b[>4;0m\x1b[=0u\x1b>\x1b]0;echo salut /tmp\x07\x1b[30m\x1b(B\x1b[m\r";
  const fin = "salut\r\n\x1b]133;D;0\x07\x1b[?25h\x1b[2m⏎\x1b(B\x1b[m      \r⏎ \r\x1b[K\x1b]0;/tmp\x07\x1b[30m\x1b(B\x1b[m";
  const invite = "\x1b]133;A;special_key=1\x07\x1b[92malice\x1b(B\x1b[m@\x1b(B\x1b[mlocalhost\x1b(B\x1b[m \x1b[32m/tmp\x1b(B\x1b[m\x1b(B\x1b[m> \x1b[K\r\x1b[22C\x1b[?2004h";
  assert.ok(!aRenduLaMain(frappe), "commande lancée, pas encore finie");
  assert.ok(!aRenduLaMain(frappe + fin), "fin annoncée, invite pas encore dessinée");
  assert.ok(aRenduLaMain(frappe + fin + invite));
});
