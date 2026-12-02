// Mémoire des onglets : la liste suit chaque ouverture et fermeture
// (`onglets_memoriser`, dans le répertoire de configuration), et l'écran
// d'accueil propose de rouvrir ce qui l'était la dernière fois. Proposé,
// jamais imposé : un onglet SSH rouvert peut demander un mot de passe, et une
// connexion directe (#189) le redemande toujours, la mémoire n'en gardant
// que l'hôte, le port et l'utilisateur.

import { invoke } from "@tauri-apps/api/core";
import { $, state } from "./etat";
import { tTexte } from "./i18n";
import { askPassword } from "./dialogues";
import { cibleIdentifiants } from "./filters";
import type { ManualTarget } from "./connexion-directe";
import { rdpSessions } from "./rdp";
import { orderedTabs } from "./raccourcis";
import { existeEncore, listeAMemoriser, nombreARestaurer, type ConnexionDirecte, type OngletMemorise, type OngletOuvert } from "./onglets-memoire";

/** Les écritures, l'une après l'autre. Relecture adverse : deux
 *  `majMemoireOnglets` non attendus (ouverture puis connexion, fermetures
 *  rapprochées) pouvaient se croiser, et la liste la plus ancienne, arrivée la
 *  dernière, écrasait la plus récente. */
let ecritures: Promise<void> = Promise.resolve();

/** Écrit la mémoire ; une erreur ici n'a pas à gêner l'utilisateur. */
function memoriser(liste: OngletMemorise[]): Promise<void> {
  ecritures = ecritures.then(() => invoke("onglets_memoriser", { onglets: liste }).then(() => {}, () => {}));
  return ecritures;
}

async function memorises(): Promise<OngletMemorise[]> {
  return invoke<OngletMemorise[]>("onglets_memorises").catch(() => []);
}

/** À chaque ouverture ou fermeture d'onglet : la mémoire suit l'état réel. */
export function majMemoireOnglets(): void {
  const ouverts: OngletOuvert[] = orderedTabs().map((o) => {
    if (o.kind === "ssh") {
      const s = state.sessions.get(o.id);
      return { kind: "ssh", alias: s?.alias ?? "", directe: s?.directe };
    }
    const b = rdpSessions.get(o.id);
    // Champs nommés : la cible garde le mot de passe pour la reconnexion, il
    // ne doit pas suivre (`listeAMemoriser` recopie encore champ par champ).
    const c = b?.target;
    // Un bureau direct n'est retenu qu'une fois connecté (relecture adverse).
    const directe: ConnexionDirecte | undefined = c && !c.hostId && b?.etat === "live"
      ? { protocole: c.vnc ? "vnc" : "rdp", host: c.host, port: c.port ?? (c.vnc ? 5900 : 3389), user: c.user }
      : undefined;
    return { kind: "rdp", hostId: b?.hostId, directe };
  });
  void memoriser(listeAMemoriser(
    ouverts,
    new Set(state.hosts.map((h) => h.alias)),
    new Set(state.rdpHosts.map((h) => h.id)),
  ));
}

/**
 * Au lancement, une fois les hôtes chargés : s'il y a quelque chose à rouvrir,
 * l'accueil le propose. `rouvrir` ouvre un onglet ; les entrées dont l'hôte a
 * disparu depuis sont passées. « Ignorer » efface la mémoire.
 */
export async function proposerRestauration(rouvrir: (o: OngletMemorise) => Promise<void>): Promise<void> {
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
  $("restaurer-texte").textContent = tTexte("restaurer-texte", { n });
  bandeau.hidden = false;
  const fermer = () => { bandeau.hidden = true; };
  $("restaurer-ok").onclick = () => {
    fermer();
    void (async () => {
      for (const o of liste) {
        if (existeEncore(o, aliasConnus, bureauxConnus)) await rouvrir(o);
      }
    })();
  };
  $("restaurer-non").onclick = () => {
    fermer();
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
 * Rouvre une connexion directe mémorisée (#189). La mémoire n'a ni mot de
 * passe ni clé : la boîte le demande, en disant la cible entière, port compris
 * (#185), sans case « mémoriser » (une connexion directe n'a pas d'entrée de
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
