// Contrôle de la reconnaissance « le shell a rendu la main » des scénarios
// de bout en bout (e2e/specs/retour-shell.js), sur les formes relevées.
//
// Ticket #181 : les scénarios de journal-doc.spec.js tapaient parfois la
// ligne suivante avant le retour de l'invite. Ils attendent maintenant une
// condition. La première reconnaissance d'invite, écrite sans exécuteur
// Windows sous la main, ignorait le préfixe `utilisateur@machine ` que
// cmd.exe porte derrière OpenSSH Server : le scénario échouait à coup sûr
// (PR #219, 3 décembre 2026). Les formes réelles sont donc fixées ici :
//
// - Windows : la ligne relevée sur l'exécuteur de GitHub ;
// - bash, zsh, fish 4 : la sortie brute de sessions jouées sur le poste du
//   mainteneur le 3 décembre 2026 (extraits) ;
// - fish 3 (Ubuntu 24.04, sans OSC 133) et PowerShell : formes déduites de
//   l'invite par défaut, faute de relevé brut.
import test from "node:test";
import assert from "node:assert/strict";
import { aRenduLaMain, estUneInvite, lignesDe } from "../../e2e/specs/retour-shell.js";

test("les invites Windows, avec ou sans PS, avec ou sans utilisateur@machine", () => {
  for (const invite of [
    "runneradmin@runnervmop6rv C:\\Users\\runneradmin>", // relevée, cmd.exe par SSH
    "runneradmin@runnervmop6rv C:\\Windows>",
    "C:\\Windows>",
    "C:\\>",
    "PS C:\\Windows>",
    "PS C:\\Users\\runneradmin>",
    "runneradmin@runnervmop6rv PS C:\\Users\\runneradmin>",
    "Quickemu@WIN11 D:\\a\\avash avec espace>",
  ]) assert.ok(estUneInvite(invite), invite);
});

test("les invites de fish sans OSC 133", () => {
  for (const invite of [
    "runner@runnervm1234 ~>",
    "runner@runnervm1234 /v/log>",
    "avalon@localhost /v/log [127]>", // relevée (fish 4, même invite par défaut)
    "runner@runnervmdxvd2 ~ [0|1]>", // relevée sur l'exécuteur (fish 3, tube dont un maillon échoue)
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
    "PS C:\\Windows> ehco juste-1796237162612", // invite et écho : la frappe est en cours
    "runneradmin@runnervmop6rv C:\\Users\\runneradmin>echo pret",
    "runner@runnervm1234 /v/log> ehco juste",
    "Password: ****",
    "+ ehco juste-1796237162612",
    "Command 'ehco' not found, did you mean:",
    "64 octets de 127.0.0.1 : icmp_seq=1 ttl=64 temps=0.028 ms",
    "<html>",
  ]) assert.ok(!estUneInvite(ligne), ligne);
});

test("cmd.exe derrière OpenSSH Server : la sortie relevée sur l'exécuteur", () => {
  // Ce que le terminal montrait à l'échec de la PR #219.
  const montre = ["echo pret", "pret", "runneradmin@runnervmop6rv C:\\Users\\runneradmin>"];
  assert.ok(aRenduLaMain(montre.join("\r\n")));
  // ConPTY pose l'invite par un positionnement en colonne 1.
  assert.ok(aRenduLaMain(`echo pret\r\npret\r\n\x1b[?25l\x1b[12;1H${montre[2]}\x1b[?25h`));
  assert.ok(!aRenduLaMain("echo pret"));
  assert.ok(!aRenduLaMain("echo pret\r\npret\r\n"));
});

test("PowerShell : ni l'écho coloré ni l'erreur en cours ne valent retour", () => {
  const echo = "\x1b[?25l\x1b[93mehco\x1b[m \x1b[37mjuste-1796\x1b[?25h\x1b[m\x1b[?25l\x1b[93m\x1b[30;16Hehco\x1b[m \x1b[37mjuste-1796237162612\x1b[?25h";
  const erreur = "\x1b[m\r\n\x1b[91mehco : The term 'ehco' is not recognized as the name of a cmdlet\r\nAt line:1 char:1\r\n+ ehco juste-1796237162612\r\n    + FullyQualifiedErrorId : CommandNotFoundException\r\n\x1b[m\r\n";
  assert.ok(!aRenduLaMain(echo), "le silence qui précède l'erreur");
  assert.ok(!aRenduLaMain(echo + "\x1b[m\r\n"));
  assert.ok(!aRenduLaMain(echo + erreur));
  assert.ok(aRenduLaMain(echo + erreur + "PS C:\\Windows> "));
  assert.ok(aRenduLaMain(echo + erreur + "\x1b]0;Windows PowerShell\x07PS C:\\Windows> "));
  // Toute la ligne repeinte depuis la colonne 1 pendant la frappe suivante.
  assert.ok(!aRenduLaMain(echo + erreur + "\x1b[30;1HPS C:\\Windows> echo ju"));
});

test("zsh préparé : la fin de commande annoncée (sortie relevée)", () => {
  const frappe = "s\x08sleep 3; echo termine\x1b[?2004l\r\r\n\x1b]133;C\x07";
  const enAvance = "echo avance-1796317317450\r\n";
  const fin = "termine\r\n\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m          \r \r\x1b]133;D;0\x07\r\x1b[0m\x1b[27m\x1b[24m\x1b[J> \x1b[K\x1b[?2004h";
  assert.ok(!aRenduLaMain(frappe));
  assert.ok(!aRenduLaMain(frappe + enAvance), "l'écho du noyau d'une ligne tapée en avance");
  assert.ok(aRenduLaMain(frappe + fin));
});

test("bash préparé : la fin de commande annoncée (sortie relevée)", () => {
  const frappe = "ping -c 6 -i 0.5 127.0.0.1\r\n\x1b[?2004l\r\x1b]133;C\x07PING 127.0.0.1 (127.0.0.1) 56(84) octets de données.\r\n";
  const fin = "rtt min/avg/max/mdev = 0.019/0.028/0.034/0.004 ms\r\n\x1b]0;avalon@localhost:~home/avalon\x07\x1b[?2004h\x1b]133;D;0\x07> ";
  assert.ok(!aRenduLaMain(frappe));
  assert.ok(aRenduLaMain(frappe + fin));
});

test("fish 4 : la commande introuvable, puis la fin annoncée (sortie relevée)", () => {
  const frappe = "\r\x1b[26Chco\x1b[K\r\x1b[29C \r\x1b[30Cjuste-1796317109651\r\x1b[49C\x1b[?2004l\x1b[?2031l\x1b[>4;0m\x1b>\r\n\x1b[m\x1b]133;C;cmdline_url=ehco%20juste-1796317109651\x1b\\\x1b]0;[localhost] ehco juste-179631710 /v/log\x1b\\\x1b[m\r";
  const fin = "introuvable\r\n\x1b]133;D;127\x1b\\\x1b[?25h\x1b[2m⏎\x1b[m      \r⏎ \r\x1b[K\x1b]0;[localhost] /v/log\x1b\\\x1b[m\x1b]133;A;click_events=1\x1b\\avalon\x1b[m@localhost\x1b[m /v/log\x1b[m\x1b[m \x1b[m[\x1b[1m127\x1b[m]\x1b[m\x1b[m> \x1b]133;B\x1b\\\x1b[K";
  assert.ok(!aRenduLaMain(frappe), "le silence pendant la recherche de la commande");
  assert.ok(aRenduLaMain(frappe + fin));
  // fish 4 annonce la fin de la commande, puis interroge le terminal avant
  // de dessiner son invite : tant qu'elle n'est pas finie (133 ; B), il n'a
  // pas rendu la main.
  const jusquAuxQuestions = frappe + "introuvable\r\n\x1b]133;D;127\x1b\\\x1b[?25h\x1b]11;?\x1b\\\x1b[6n\x1b[0c";
  assert.ok(!aRenduLaMain(jusquAuxQuestions), "fin de commande annoncée, invite pas encore dessinée");
  assert.ok(!aRenduLaMain(jusquAuxQuestions + "\x1b]133;A;click_events=1\x1b\\avalon@localhost /v/log> "));
  assert.ok(aRenduLaMain(jusquAuxQuestions + "\x1b]133;A;click_events=1\x1b\\avalon@localhost /v/log> \x1b]133;B\x1b\\"));
  // La même invite, sans les marqueurs (fish 3) : reconnue à sa forme.
  // eslint-disable-next-line no-control-regex
  const sansMarqueurs = (t) => t.replace(/\x1b\]133;[^\x07\x1b]*(\x07|\x1b\\)/g, "");
  assert.ok(!aRenduLaMain(sansMarqueurs(frappe)));
  assert.ok(!aRenduLaMain(sansMarqueurs(frappe) + "Command 'ehco' not found, did you mean:\r\n"));
  assert.ok(aRenduLaMain(sansMarqueurs(frappe + fin)));
  assert.equal(lignesDe(sansMarqueurs(frappe + fin)).filter((l) => l !== "").at(-1), "avalon@localhost /v/log [127]>");
});
