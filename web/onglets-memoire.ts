// Mémoire des onglets, la partie pure : ce qui vaut la peine d'être retenu et
// ce qui vaut encore la peine d'être proposé. Le cœur garde la liste dans le
// répertoire de configuration ; l'écran d'accueil est dans
// onglets-restauration.ts.

/** Une connexion directe, telle qu'elle se retient : hôte, port, utilisateur.
 *  Jamais de mot de passe, de clé ni de phrase de passe (#189). */
export type ConnexionDirecte = { protocole: "ssh" | "rdp" | "vnc"; host: string; port: number; user: string };

export type OngletMemorise =
  | { kind: "ssh"; alias: string }
  | { kind: "rdp"; host_id: string }
  | ({ kind: "directe" } & ConnexionDirecte);

/** Un onglet ouvert, tel que `orderedTabs` le décrit, avec ce qui l'identifie.
 *  `directe` : la cible d'une connexion saisie à la main. */
export type OngletOuvert =
  | { kind: "ssh"; alias: string; directe?: ConnexionDirecte }
  | { kind: "rdp"; hostId?: string; directe?: ConnexionDirecte };

/** Part des connexions directes : chacune redemande un mot de passe à la
 *  réouverture, huit boîtes à la suite suffisent. Même borne côté cœur. */
export const DIRECTES_MAX = 8;

/** Bornes d'une cible plausible, les mêmes que le cœur (`onglets.rs`), en
 *  octets UTF-8 comme lui : comptées en unités UTF-16, 200 « é » passaient ici
 *  et étaient refusés là-bas (relecture adverse). */
const HOTE_MAX = 255;
const UTILISATEUR_MAX = 256;
const PROTOCOLES = new Set(["ssh", "rdp", "vnc"]);
const octets = (s: string) => new TextEncoder().encode(s).length;

/**
 * Ce qui ne va pas dans une cible saisie à la main, en clé de traduction, ou
 * `null`. Relecture adverse de #189 : « alice:motdepasse@srv » tapé dans
 * l'adresse était accepté, puis retenu par la mémoire des onglets et
 * réaffiché au lancement suivant. L'adresse n'a ni « @ » ni blanc,
 * l'utilisateur n'a pas de « : » ; le cœur applique la même règle.
 */
export function defautCibleDirecte(host: string, user: string): string | null {
  if (host.includes("@") || /\s/.test(host)) return "cd-adresse-sans-identifiant";
  if (user.includes(":")) return "cd-utilisateur-sans-deux-points";
  return null;
}

/**
 * La copie d'une connexion directe qui part sur le disque : quatre champs
 * NOMMÉS, jamais un étalement. La cible d'un onglet direct garde son mot de
 * passe en mémoire pour la reconnexion ; `{ ...cible }` l'aurait écrit dans
 * onglets.json. `null` pour une cible invalide.
 */
function copieSure(d: ConnexionDirecte): ConnexionDirecte | null {
  const valide =
    PROTOCOLES.has(d.protocole) &&
    typeof d.host === "string" && d.host.length > 0 && octets(d.host) <= HOTE_MAX &&
    typeof d.user === "string" && octets(d.user) <= UTILISATEUR_MAX &&
    defautCibleDirecte(d.host, d.user) === null &&
    Number.isInteger(d.port) && d.port >= 1 && d.port <= 65535;
  return valide ? { protocole: d.protocole, host: d.host, port: d.port, user: d.user } : null;
}

/**
 * Ce qui se rouvre : un hôte encore déclaré dans `~/.ssh/config`, un bureau
 * enregistré, et depuis #189 (audit UX du 2 décembre 2026) une connexion
 * directe, par son hôte, son port et son utilisateur seulement : elle a le
 * même profil qu'un hôte SSH sans clé, qui redemande déjà un mot de passe.
 * Un hôte déclaré reste retenu par son alias. Les doublons sont gardés : deux
 * onglets sur le même hôte se rouvrent à deux.
 */
export function listeAMemoriser(
  ouverts: OngletOuvert[],
  aliasConnus: ReadonlySet<string>,
  bureauxConnus: ReadonlySet<string>,
): OngletMemorise[] {
  const out: OngletMemorise[] = [];
  let directes = 0;
  for (const o of ouverts) {
    if (o.kind === "ssh" && aliasConnus.has(o.alias)) {
      out.push({ kind: "ssh", alias: o.alias });
    } else if (o.kind === "rdp" && o.hostId && bureauxConnus.has(o.hostId)) {
      out.push({ kind: "rdp", host_id: o.hostId });
    } else if (o.directe && directes < DIRECTES_MAX) {
      const d = copieSure(o.directe);
      if (d) {
        out.push({ kind: "directe", ...d });
        directes++;
      }
    }
  }
  return out;
}

/** Ce que la proposition doit dire, avant traduction : rien, ou combien. Une
 *  connexion directe ne dépend d'aucune configuration : elle compte toujours. */
export function nombreARestaurer(memorises: OngletMemorise[], aliasConnus: ReadonlySet<string>, bureauxConnus: ReadonlySet<string>): number {
  return memorises.filter((m) => existeEncore(m, aliasConnus, bureauxConnus)).length;
}

/** L'entrée peut-elle encore se rouvrir ? */
export function existeEncore(m: OngletMemorise, aliasConnus: ReadonlySet<string>, bureauxConnus: ReadonlySet<string>): boolean {
  if (m.kind === "ssh") return aliasConnus.has(m.alias);
  if (m.kind === "rdp") return bureauxConnus.has(m.host_id);
  return true;
}
