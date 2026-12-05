// Connexion directe (sans `~/.ssh/config`) : formulaire SSH ou RDP.

import { invoke } from "@tauri-apps/api/core";
import { $, RdpHostT } from "./etat";
import { loadHosts, openDoom, openManualSession, openSerie } from "./main";
import { choisirDossierPartage, openRdp } from "./rdp";
import { askConfirm, askPassword } from "./dialogues";
import { cibleIdentifiants, isHostKeyChanged, nettoyerMarqueurs, nettoyerPourTerminal } from "./filters";
import { t, tTexte } from "./i18n";
import { defautCibleDirecte } from "./onglets-memoire";

type PortSerie = { chemin: string; description: string };

// ---------- Connexion directe (sans ~/.ssh/config) ----------

export type ManualTarget = {
  addr: string;
  port: number | null;
  user: string;
  password: string | null;
  key_path: string | null;
};

const manualModal = () => $("manual-modal");
const manualError = () => $("m-error");

export function manualOpen() {
  manualError().hidden = true;
  manualSyncProto();
  manualModal().classList.add("open");
  ($("m-addr") as HTMLInputElement).focus();
  void listerPortsSerie();
}

/** Les ports série du poste, proposés dans la liste du champ. */
async function listerPortsSerie(): Promise<void> {
  const liste = $("m-serie-ports") as HTMLDataListElement;
  let ports: PortSerie[];
  try {
    ports = await invoke<PortSerie[]>("serie_ports");
  } catch (e) {
    // Audit du 12 septembre 2026 (C-SIL-12, contrat K2) : l'échec de
    // l'énumération (droits sur /dev, libudev absent, erreur de `serialport`)
    // était pris pour une liste vide et affiché « aucun port série » ;
    // l'utilisateur débranchait son adaptateur pour rien. Le chemin reste
    // saisissable à la main.
    liste.textContent = "";
    $("m-serie-hint").textContent = tTexte("serie-enumeration-impossible", { e: String(e) });
    return;
  }
  liste.textContent = "";
  for (const p of ports) {
    const o = document.createElement("option");
    o.value = p.chemin;
    if (p.description) o.label = p.description;
    liste.appendChild(o);
  }
  $("m-serie-hint").textContent = ports.length === 0
    ? t("serie-aucun-port")
    : tTexte("serie-ports-trouves", { n: ports.length });
}

/** Le protocole choisi dans le formulaire. */
function protocoleChoisi(): "ssh" | "rdp" | "vnc" | "serie" {
  const v = (document.querySelector('input[name="proto"]:checked') as HTMLInputElement | null)?.value;
  return v === "rdp" || v === "vnc" || v === "serie" ? v : "ssh";
}

/** Adapte le formulaire au protocole : un bureau (RDP ou VNC) n'a ni clé, ni
 *  sauvegarde config ; en VNC l'utilisateur est facultatif ; un port série n'a
 *  ni adresse, ni utilisateur, ni mot de passe. */
function manualSyncProto() {
  const proto = protocoleChoisi();
  const serie = proto === "serie";
  const bureau = proto === "rdp" || proto === "vnc";
  $("m-addr-row").hidden = serie;
  $("m-port-row").hidden = serie;
  $("m-user-row").hidden = serie;
  $("m-serie-row").hidden = !serie;
  $("m-serie-vitesse-row").hidden = !serie;
  ($("m-addr") as HTMLInputElement).required = !serie;
  $("m-auth-switch").hidden = bureau || serie;
  $("m-key-row").hidden = bureau || serie || (document.querySelector('input[name="auth"]:checked') as HTMLInputElement | null)?.value !== "key";
  $("m-save-row").hidden = bureau || serie;
  $("m-alias-row").hidden = bureau || serie || !($("m-save") as HTMLInputElement).checked;
  // Mot de passe toujours visible pour un bureau (seule auth), sinon selon le mode.
  if (bureau) $("m-password-row").hidden = false;
  else if (serie) $("m-password-row").hidden = true;
  else manualSyncAuthRows();
  $("m-rdp-remember-row").hidden = !bureau;
  $("m-rdp-save-row").hidden = !bureau;
  $("m-rdp-name-row").hidden = !bureau || !($("m-rdp-save") as HTMLInputElement).checked;
  $("m-vnc-hint").hidden = proto !== "vnc";
  // Le lecteur partagé n'existe qu'en RDP : VNC n'a pas de canal pour ça.
  $("m-rdp-partage-row").hidden = proto !== "rdp";
  // L'utilisateur n'est plus exigé ici : s'il manque, la boîte d'identifiants
  // le demande à la connexion (retour du mainteneur, 5 décembre 2026).
  ($("m-port") as HTMLInputElement).placeholder = proto === "rdp" ? "3389" : proto === "vnc" ? "5900" : "22";
  ($("m-password") as HTMLInputElement).placeholder = "";
}

function manualClose() {
  manualModal().classList.remove("open");
  ($("manual-form") as HTMLFormElement).reset();
  manualSyncAuthRows();
  manualSyncSaveRow();
  manualSyncProto();
}

/** N'affiche que le champ correspondant au mode d'authentification choisi. */
export function manualSyncSaveRow() {
  $("m-alias-row").hidden = !($("m-save") as HTMLInputElement).checked;
}

function manualSyncAuthRows() {
  const mode = (document.querySelector('input[name="auth"]:checked') as HTMLInputElement | null)?.value;
  $("m-password-row").hidden = mode !== "password";
  $("m-key-row").hidden = mode !== "key";
}

/**
 * Demande l'utilisateur dans la boîte d'identifiants, seul ou avec le mot de
 * passe, et redemande tant que la saisie porte un « : » (voir
 * `defautCibleDirecte`). `null` si la personne annule.
 */
async function demanderUtilisateur(cible: string, mode: "avec" | "seul") {
  let erreur: string | undefined;
  for (;;) {
    const rep = await askPassword(cible, erreur, undefined, { utilisateur: mode });
    if (!rep?.user) return null;
    const defaut = defautCibleDirecte("x", rep.user);
    if (!defaut) return { user: rep.user, password: rep.password, memoriser: rep.remember };
    erreur = t(defaut);
  }
}

/**
 * Les identifiants d'un bureau RDP direct, complétés par la boîte quand il en
 * manque : utilisateur et mot de passe ensemble si l'utilisateur manque, le
 * mot de passe seul s'il n'est ni saisi ni au trousseau. `null` sur annulation.
 */
async function identifiantsBureau(addr: string, port: number, user: string, password: string) {
  if (!user) return demanderUtilisateur(cibleIdentifiants({ user: "", host: addr, port }, "rdp"), "avec");
  if (password) return { user, password, memoriser: false };
  const connu = await invoke<boolean>("rdp_password_known", { host: addr, port, user, protocole: "rdp" }).catch(() => false);
  // Vide et connu : `rdp_open` le lira lui-même dans le trousseau.
  if (connu) return { user, password: "", memoriser: false };
  const rep = await askPassword(cibleIdentifiants({ user, host: addr, port }, "rdp"));
  return rep ? { user, password: rep.password, memoriser: rep.remember } : null;
}

export function manualReadForm(): ManualTarget {
  const val = (id: string) => ($(id) as HTMLInputElement).value.trim();
  const mode = (document.querySelector('input[name="auth"]:checked') as HTMLInputElement).value;
  const portRaw = val("m-port");
  return {
    addr: val("m-addr"),
    port: portRaw ? Number(portRaw) : null,
    user: val("m-user"),
    // Mot de passe lu brut (pas de trim) : ses espaces de bord font partie du
    // secret (audit du 7 septembre 2026). `|| null` sur la valeur brute garde
    // la distinction du vide, mais « espaces seuls » reste un vrai mot de passe.
    password: mode === "password" ? ($("m-password") as HTMLInputElement).value || null : null,
    key_path: mode === "key" ? val("m-key") || null : null,
  };
}

export async function manualSubmit(ev: Event) {
  ev.preventDefault();
  const submit = $("m-submit") as HTMLButtonElement;
  const proto = protocoleChoisi();
  if (proto === "serie") {
    const chemin = ($("m-serie-chemin") as HTMLInputElement).value.trim();
    const vitesse = Number(($("m-serie-vitesse") as HTMLSelectElement).value);
    if (!chemin) {
      manualError().textContent = t("cd-port-serie-requis");
      manualError().hidden = false;
      return;
    }
    manualClose();
    // L'échec s'affiche dans l'onglet lui-même, comme pour un hôte SSH.
    await openSerie({ chemin, vitesse }).catch(() => {});
    return;
  }
  if (proto !== "ssh") {
    // Bureau distant : on passe par le sidecar, pas de sauvegarde ~/.ssh.
    const vnc = proto === "vnc";
    const addr = ($("m-addr") as HTMLInputElement).value.trim();
    let user = ($("m-user") as HTMLInputElement).value.trim();
    let password = ($("m-password") as HTMLInputElement).value;
    if (!addr) {
      manualError().textContent = t("cd-adresse-requise");
      manualError().hidden = false;
      return;
    }
    const defaut = defautCibleDirecte(addr, user);
    if (defaut) {
      manualError().textContent = t(defaut);
      manualError().hidden = false;
      return;
    }
    const portRaw = ($("m-port") as HTMLInputElement).value.trim();
    const rport = portRaw ? Number(portRaw) : (vnc ? 5900 : 3389);
    const enregistrer = ($("m-rdp-save") as HTMLInputElement).checked;
    let memoriser = ($("m-rdp-remember") as HTMLInputElement).checked;
    const nomRdp = ($("m-rdp-name") as HTMLInputElement).value.trim();
    const partage = vnc ? "" : ($("m-rdp-partage") as HTMLInputElement).value.trim();
    // Le volet SSH refuse un alias vide avant d'enregistrer ; le volet RDP
    // acceptait n'importe quoi et posait dans la barre latérale une ligne sans
    // libellé, que même sa suppression ne savait plus nommer.
    if (enregistrer && !nomRdp) {
      manualError().textContent = t("cd-nom-bureau");
      manualError().hidden = false;
      return;
    }
    // Identifiants manquants : on les demande, au lieu de partir sans eux.
    // Signalé le 5 décembre 2026 en usage réel : une première connexion RDP
    // sans mot de passe échouait (un mot de passe vide veut dire « lis le
    // trousseau », qui n'avait rien), et il fallait recliquer sur le bureau
    // dans la barre latérale pour obtenir la demande. Le VNC classique n'a
    // pas d'utilisateur et peut ne pas avoir de mot de passe : rien à demander.
    if (!vnc) {
      const identifiants = await identifiantsBureau(addr, rport, user, password);
      if (!identifiants) return;
      ({ user, password } = identifiants);
      memoriser ||= identifiants.memoriser;
    }
    submit.disabled = true;
    const libelleRdp = submit.textContent;
    submit.textContent = t("cd-connexion-en-cours");
    // Le bureau tel qu'il vient d'être enregistré : l'onglet doit porter son
    // nom et la ligne de la barre latérale sa pastille verte, sans avoir à
    // fermer l'onglet et rouvrir depuis la liste. Signalé le 11 septembre 2026
    // en usage réel : `openRdp` partait sans `hostId` ni `name`, l'onglet
    // s'intitulait « utilisateur@adresse » et la session n'était rattachée à
    // aucune ligne, la pastille (calculée par identifiant) restait éteinte.
    let enregistre: RdpHostT | null = null;
    try {
      if (enregistrer) {
        enregistre = await invoke<RdpHostT>("rdp_host_save", {
          id: null, name: nomRdp,
          host: addr, port: rport, user, width: 0, height: 0, protocole: proto,
          partage: partage || null,
        });
      }
      // « Mémoriser le mot de passe » était imbriqué dans « Enregistrer la
      // connexion » : cochée seule, la case ne faisait rien et le mot de passe
      // était redemandé à la connexion suivante, sans le moindre message.
      if (memoriser && password) {
        await invoke("rdp_password_save", { host: addr, port: rport, user, password, protocole: proto });
      }
      if (enregistrer || memoriser) await loadHosts();
    } catch (e) {
      manualError().textContent = e instanceof Error ? e.message : String(e);
      manualError().hidden = false;
      return;
    } finally {
      submit.disabled = false;
      submit.textContent = libelleRdp;
    }
    manualClose();
    await openRdp({
      host: addr, port: rport, user, password, vnc, partage: partage || undefined,
      hostId: enregistre?.id, name: enregistre?.name,
    });
    return;
  }
  const target = manualReadForm();
  // L'hôte « doom », sans port : un onglet local, aucune connexion (voir
  // `openDoom`). Une vraie machine de ce nom se joint en donnant son port.
  if (target.addr.toLowerCase() === "doom" && target.port === null) {
    manualClose();
    await openDoom().catch(() => {});
    return;
  }
  // Un identifiant glissé dans l'adresse ou l'utilisateur ne part nulle part
  // (#189, relecture adverse).
  const defaut = defautCibleDirecte(target.addr, target.user);
  if (defaut) {
    manualError().textContent = t(defaut);
    manualError().hidden = false;
    return;
  }
  manualError().hidden = true;
  // Pas d'utilisateur : on le demande (champ vide, jamais deviné). Le mot de
  // passe, lui, n'est demandé qu'ensuite et seulement si le serveur le veut.
  if (!target.user) {
    const user = await demanderUtilisateur(
      cibleIdentifiants({ user: "", host: target.addr, port: target.port }, "ssh"), "seul",
    );
    if (!user) return;
    target.user = user.user;
  }
  submit.disabled = true;
  submit.textContent = t("cd-connexion-en-cours");
  // Retenu hors du bloc : l'onglet doit porter ce nom-là, pas
  // « utilisateur@adresse ».
  let alias: string | undefined;
  let enregistre = false;
  // Alias lu même si la case est décochée : après un enregistrement réussi
  // suivi d'un échec de connexion, on décoche (voir plus bas) mais l'hôte
  // porte toujours ce nom ; l'onglet du nouvel essai doit le garder plutôt
  // que de retomber sur « utilisateur@adresse ».
  const aliasSaisi = ($("m-alias") as HTMLInputElement).value.trim();
  try {
    if (($("m-save") as HTMLInputElement).checked) {
      // Enregistrer AVANT de connecter : si l'ecriture echoue (alias deja
      // pris, fichier illisible), l'utilisateur le voit dans le formulaire
      // plutot que de decouvrir plus tard que rien n'a ete sauve.
      alias = aliasSaisi;
      if (!alias) throw new Error(t("cd-nom-hote"));
      await invoke("host_save", {
        alias,
        addr: target.addr,
        port: target.port,
        user: target.user,
        keyPath: target.key_path,
        proxyJump: null,
        tags: null,
      });
      await loadHosts();
      // Trouvé par l'audit du 7 septembre 2026 : host_save précède la connexion,
      // mais si celle-ci échouait ensuite (mot de passe faux) le formulaire
      // restait ouvert avec « Enregistrer cet hôte » encore coché ; le second
      // submit rappelait host_save, refusé par append_host (« déjà déclaré »),
      // une erreur sans rapport qui bloquait toute reconnexion depuis la modale.
      // L'hôte est désormais en config : on décoche pour ne plus le réécrire.
      enregistre = true;
      ($("m-save") as HTMLInputElement).checked = false;
      manualSyncSaveRow();
    } else if (aliasSaisi) {
      // Case déjà décochée (enregistrement réussi au submit précédent) :
      // on ne réécrit pas l'hôte, mais on garde son nom pour l'onglet.
      alias = aliasSaisi;
    }
    await openManualSession(target, alias);
    manualClose();
  } catch (e) {
    // Trouvé par l'audit du 7 septembre 2026 : le cœur préfixe certains messages
    // d'un marqueur destiné à l'interface ([AVASH_HOST_KEY_CHANGED],
    // [AVASH_PASSWORD_REQUIRED], [AVASH_ANNULE]). Affichés bruts, ils n'avaient
    // aucun sens ; et pour une clé d'hôte changée (serveur réinstallé), la
    // connexion directe n'offrait aucune sortie — il fallait éditer known_hosts
    // à la main — alors que le chemin par alias propose de l'oublier. On reprend
    // ce flux ici, puis on retire tout marqueur restant avant affichage.
    const msg = e instanceof Error ? e.message : String(e);
    if (isHostKeyChanged(msg)) {
      // `nettoyerPourTerminal` en plus depuis l'audit du 9 septembre 2026 : le
      // message peut porter du texte du serveur, dont des retours à la ligne en
      // nombre qui repousseraient les boutons de la boîte hors de l'écran.
      const clean = nettoyerPourTerminal(nettoyerMarqueurs(msg));
      const ok = await askConfirm(`${clean}\n\n${t("cle-hote-oublier-question")}`);
      if (!ok) {
        manualError().textContent = clean;
        manualError().hidden = false;
        return;
      }
      try {
        await invoke("known_hosts_forget", { addr: target.addr, port: target.port });
        // Un seul nouvel essai, sans ré-enregistrer l'hôte : l'alias existe déjà
        // (host_save au-dessus a réussi), le réécrire échouerait.
        await openManualSession(target, alias);
        manualClose();
      } catch (fe) {
        manualError().textContent = nettoyerMarqueurs(fe instanceof Error ? fe.message : String(fe));
        manualError().hidden = false;
      }
    } else {
      // La case vient peut-être d'être décochée après un enregistrement réussi :
      // on le rappelle, sinon ce décochage silencieux laisserait croire que
      // l'hôte n'a pas été sauvé.
      const clean = nettoyerMarqueurs(msg);
      manualError().textContent = enregistre ? `${t("cd-hote-enregistre")} ${clean}` : clean;
      manualError().hidden = false;
    }
  } finally {
    submit.disabled = false;
    submit.textContent = t("se-connecter");
  }
}

// Cablage du formulaire de connexion directe.
$("manual-btn").addEventListener("click", manualOpen);
$("m-cancel").addEventListener("click", manualClose);
$("manual-form").addEventListener("submit", manualSubmit);
$("m-save").addEventListener("change", manualSyncSaveRow);
// Pre-remplir le nom avec l'adresse : c'est presque toujours ce qu'on veut.
$("m-addr").addEventListener("blur", () => {
  const alias = $("m-alias") as HTMLInputElement;
  if (!alias.value.trim()) alias.value = ($("m-addr") as HTMLInputElement).value.trim();
});
document
  .querySelectorAll('input[name="auth"]')
  .forEach((r) => r.addEventListener("change", manualSyncAuthRows));
document.querySelectorAll('input[name="proto"]').forEach((r) => r.addEventListener("change", manualSyncProto));
$("m-rdp-save").addEventListener("change", manualSyncProto);
$("m-rdp-partage-choisir").addEventListener("click", () => void choisirDossierPartage($("m-rdp-partage") as HTMLInputElement));
// Fermeture à Échap seulement (pas au clic dehors : évite de perdre la saisie).
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && manualModal().classList.contains("open")) manualClose();
});
manualSyncAuthRows();
