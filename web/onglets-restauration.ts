// Mémoire des onglets : la liste suit chaque ouverture et fermeture
// (`onglets_memoriser`, dans le répertoire de configuration), et l'écran
// d'accueil propose de rouvrir ce qui l'était la dernière fois. Proposé,
// jamais imposé : un onglet SSH rouvert peut demander un mot de passe, et une
// connexion directe le redemande toujours, la mémoire n'en gardant
// que l'hôte, le port et l'utilisateur.

import { invoke } from "@tauri-apps/api/core";
import { $, sansHoteDistant, state } from "./etat";
import { pluriel, tTexte } from "./i18n";
import { askPassword } from "./dialogues";
import { cibleIdentifiants } from "./filters";
import type { ManualTarget } from "./connexion-directe";
import { rdpSessions } from "./rdp";
import { orderedTabs } from "./raccourcis";
import { DIRECTES_MAX, existeEncore, listeAMemoriser, nombreARestaurer, type ConnexionDirecte, type OngletMemorise, type OngletOuvert } from "./onglets-memoire";

/** Les écritures, l'une après l'autre : deux `majMemoireOnglets` non attendus
 *  pourraient se croiser, et la liste la plus ancienne écraser la plus récente. */
let ecritures: Promise<void> = Promise.resolve();

/** Écrit la mémoire ; une erreur ici n'a pas à gêner l'utilisateur. */
function memoriser(liste: OngletMemorise[]): Promise<void> {
  ecritures = ecritures.then(() => invoke("onglets_memoriser", { onglets: liste }).then(() => {}, () => {}));
  return ecritures;
}

async function memorises(): Promise<OngletMemorise[]> {
  return invoke<OngletMemorise[]>("onglets_memorises").catch(() => []);
}

/** Les entrées d'une restauration pas encore rouvertes. La réouverture attend
 *  chaque connexion (mot de passe, délai réseau) : sans elles, la mémoire
 *  réécrite au premier onglet rouvert oublierait les suivantes si Avash se
 *  fermait entre-temps. */
let restantes: OngletMemorise[] = [];

/** Les onglets ouverts, puis ceux qui restent à rouvrir (sans doublon, et
 *  toujours au plus `DIRECTES_MAX` connexions directes). */
function avecRestantes(liste: OngletMemorise[]): OngletMemorise[] {
  if (restantes.length === 0) return liste;
  const cle = (o: OngletMemorise) => JSON.stringify(o);
  const vus = new Set(liste.map(cle));
  let directes = liste.filter((o) => o.kind === "directe").length;
  const out = [...liste];
  for (const o of restantes) {
    if (vus.has(cle(o))) continue;
    if (o.kind === "directe") {
      if (directes >= DIRECTES_MAX) continue;
      directes++;
    }
    vus.add(cle(o));
    out.push(o);
  }
  return out;
}

/** Jusqu'à quand la mémoire garde les onglets d'avant une mise à jour. */
let figeeJusqua = 0;

/** Avant de fermer les onglets pour une mise à jour : la mémoire garde ceux qui
 *  étaient ouverts, et Avash les propose en redémarrant. Une minute, au cas où
 *  l'installation échouerait. */
export function figerLaMemoire(): void {
  figeeJusqua = Date.now() + 60_000;
}

/** À chaque ouverture ou fermeture d'onglet : la mémoire suit l'état réel. */
export function majMemoireOnglets(): void {
  if (Date.now() < figeeJusqua) return;
  const ouverts: OngletOuvert[] = orderedTabs().map((o) => {
    if (o.kind === "ssh") {
      const s = state.sessions.get(o.id);
      // Une console série ou un terminal local n'est l'onglet d'aucun hôte,
      // quel que soit son libellé : rien à rouvrir.
      return { kind: "ssh", alias: s && !sansHoteDistant(s) ? s.alias : "", directe: s?.directe };
    }
    const b = rdpSessions.get(o.id);
    // Champs nommés : la cible garde le mot de passe pour la reconnexion, il
    // ne doit pas suivre (`listeAMemoriser` recopie encore champ par champ).
    const c = b?.target;
    // Un bureau direct n'est retenu qu'une fois connecté.
    const directe: ConnexionDirecte | undefined = c && !c.hostId && b?.etat === "live"
      ? { protocole: c.vnc ? "vnc" : "rdp", host: c.host, port: c.port ?? (c.vnc ? 5900 : 3389), user: c.user }
      : undefined;
    return { kind: "rdp", hostId: b?.hostId, directe };
  });
  void memoriser(avecRestantes(listeAMemoriser(
    ouverts,
    new Set(state.hosts.map((h) => h.alias)),
    new Set(state.rdpHosts.map((h) => h.id)),
  )));
}

/**
 * Au lancement, une fois les hôtes chargés : s'il y a quelque chose à rouvrir,
 * l'accueil le propose. `rouvrir` ouvre un onglet, les suivants derrière le
 * premier : chacun attend le précédent, et prendrait sinon le clavier au milieu
 * d'une commande ; les entrées dont l'hôte a
 * disparu depuis sont passées. « Ignorer » efface la mémoire.
 */
export async function proposerRestauration(rouvrir: (o: OngletMemorise, derriere: boolean) => Promise<void>): Promise<void> {
  const bandeau = $("restaurer");
  const liste = await memorises();
  const aliasConnus = new Set(state.hosts.map((h) => h.alias));
  const bureauxConnus = new Set(state.rdpHosts.map((h) => h.id));
  const n = nombreARestaurer(liste, aliasConnus, bureauxConnus);
  // Un onglet déjà ouvert entre-temps (double-clic pendant le chargement) :
  // la proposition n'a plus de sens, la mémoire suit déjà ce qui est ouvert.
  if (n === 0 || orderedTabs().length > 0) {
    bandeau.hidden = true;
    return;
  }
  $("restaurer-texte").textContent = tTexte(pluriel(n) ? "restaurer-texte-pluriel" : "restaurer-texte", { n });
  bandeau.hidden = false;
  const fermer = () => { bandeau.hidden = true; };
  $("restaurer-ok").onclick = () => {
    fermer();
    const aRouvrir = liste.filter((o) => existeEncore(o, aliasConnus, bureauxConnus));
    restantes = [...aRouvrir];
    void (async () => {
      try {
        for (const [i, o] of aRouvrir.entries()) {
          // Retirée une fois rouverte : pendant l'attente, elle est encore à
          // retenir (un onglet ouvert et sa restante se confondent).
          await rouvrir(o, i > 0).catch(() => {});
          restantes = restantes.slice(1);
        }
      } finally {
        restantes = [];
      }
    })();
  };
  $("restaurer-non").onclick = () => {
    fermer();
    // Le bouton disparaît avec le bandeau : le clavier passe à la suite.
    $($("terminal-empty").classList.contains("avec-hotes") ? "hotes-q" : "empty-connect").focus();
    void memoriser([]);
  };
}

/** Ce qu'il faut pour rouvrir une connexion directe, branché par le module
 *  d'entrée (qui possède les onglets SSH) : l'ouverture SSH et celle d'un
 *  bureau. */
export type OuvreursDirects = {
  ssh: (cible: ManualTarget) => Promise<void>;
  bureau: (cible: { host: string; port: number; user: string; password: string; vnc: boolean }) => Promise<void>;
};

/**
 * Rouvre une connexion directe mémorisée. La mémoire n'a ni mot de
 * passe ni clé : la boîte le demande, en disant la cible entière, port compris,
 * sans case « mémoriser » (une connexion directe n'a pas d'entrée de
 * trousseau à elle). Annuler passe à la suivante : rien ne se connecte sans
 * ce geste.
 */
export async function rouvrirConnexionDirecte(o: Extract<OngletMemorise, { kind: "directe" }>, ouvrir: OuvreursDirects): Promise<void> {
  const rep = await askPassword(cibleIdentifiants(o, o.protocole), undefined, () => true, { sansMemoire: true });
  if (!rep) return;
  if (o.protocole === "ssh") {
    await ouvrir.ssh({ addr: o.host, port: o.port, user: o.user, password: rep.password, key_path: null });
  } else {
    await ouvrir.bureau({ host: o.host, port: o.port, user: o.user, password: rep.password, vnc: o.protocole === "vnc" });
  }
}
