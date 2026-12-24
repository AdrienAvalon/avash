// Tunnels SSH : liste, formulaire, rafraîchissement.

import { invoke } from "@tauri-apps/api/core";
import { ic } from "./icons";
import { etiquetteHote, relanceMotDePasse, describeTunnel, tunnelFlag, tunnelTraffic, activeTunnelsByHost, type TunnelDef, type TunnelStatus, type TunnelKind } from "./filters";
import { $, state } from "./etat";
import { askConfirm, askPassword, garderClavier } from "./dialogues";
import { notifyErreur } from "./notifications";
import { rafraichirLignes } from "./main";
import { langue, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

// ---------- Tunnels SSH ----------

export const tunnels = {
  defs: [] as TunnelDef[],
  status: new Map<string, TunnelStatus>(),
  /** Alias -> nombre de tunnels vivants (badge de la barre laterale). */
  byHost: new Map<string, number>(),
  /** Alias preselectionne quand la modale s'ouvre depuis un hote. */
  focusAlias: null as string | null,
  timer: null as number | null,
  /** Tunnels en cours de demarrage : evite le double clic. */
  busy: new Set<string>(),
  /**
   * Motif du dernier echec de demarrage, par id. Le coeur renvoie Err avant
   * d'inscrire un statut quand la
   * connexion ou Tunnel::open echoue, donc `status` ne liste rien et la ligne
   * n'a pas de last_error a montrer ; on garde le motif ici pour l'afficher sur
   * la ligne (.terr). Vide au succes, a l'arret et a la suppression.
   */
  erreurs: new Map<string, string>(),
};

const tunnelsModal = () => $("tunnels-modal");

/** Ouverture en cours par tunnel : un jeton par tentative. « Annuler » retire le
 *  jeton ; la tentative qui ne retrouve plus le sien sait qu'elle a été
 *  abandonnée et se tait, même si une nouvelle tentative a pris la suite. */
const ouvertures = new Map<string, object>();

// Quand tunnel_defs/tunnel_status echoue, #t-error peut etre invisible (modale
// fermee quand le minuteur de fond tourne) : on notifie, mais une seule fois
// par transition succes -> echec, sinon un coeur en panne
// cracherait un bandeau a chaque tick (1,5 s modale ouverte, 5 s au repos).
let refreshEnEchec = false;

/** Recharge definitions + etats, puis redessine liste et badges. */
async function tunnelsRefresh() {
  try {
    const [defs, status] = await Promise.all([
      invoke<TunnelDef[]>("tunnel_defs"),
      invoke<TunnelStatus[]>("tunnel_status"),
    ]);
    // L'un et l'autre, ou rien : une réponse inattendue garde l'état d'avant.
    const etats = new Map(status.map((s) => [s.id, s]));
    tunnels.defs = [...defs];
    tunnels.status = etats;
    refreshEnEchec = false;
  } catch (e) {
    if (!refreshEnEchec) notifyErreur(tTexte("tunnels-etat-indisponible", { e: messageCoeur(e) }));
    refreshEnEchec = true;
    return;
  }
  const before = tunnels.byHost;
  tunnels.byHost = activeTunnelsByHost(tunnels.defs, tunnels.status);
  // Redessiner la liste d'hotes a chaque tick coûterait pour rien : on ne le
  // fait que si un badge change, et seulement pour les lignes concernées
  // (renderHosts reconstruirait toute la barre latérale, focus et défilement
  // compris).
  const changes = [...new Set([...before.keys(), ...tunnels.byHost.keys()])].filter(
    (alias) => before.get(alias) !== tunnels.byHost.get(alias),
  );
  if (changes.length > 0) rafraichirLignes(changes.map((alias) => `ssh:${alias}`));
  if (tunnelsModal().classList.contains("open")) rendreSiChange();
}

/** Ce qui décide de la forme de la liste : tout sauf les compteurs de trafic,
 *  qui changent à chaque tic d'un tunnel actif. */
function empreinteListe(): string {
  return JSON.stringify([
    langue(),
    tunnels.focusAlias,
    tunnels.defs,
    tunnels.defs.map((d) => {
      const st = tunnels.status.get(d.id);
      return st ? [st.alive, st.last_error] : null;
    }),
    [...tunnels.busy],
    [...tunnels.erreurs],
  ]);
}
let dernierRendu: string | null = null;

/** Le tic de rafraîchissement : la liste n'est recréée que si sa forme a
 *  changé ; sinon seuls les compteurs de trafic s'écrivent en place. Recréer
 *  les lignes à chaque tic remplaçait le bouton sous le pointeur entre
 *  l'appui et le relâchement : le clic était perdu sans un mot. */
function rendreSiChange() {
  if (empreinteListe() !== dernierRendu) {
    renderTunnels();
    return;
  }
  for (const d of tunnels.defs) {
    const st = tunnels.status.get(d.id);
    if (!st?.alive) continue;
    const stats = $("tunnel-list").querySelector<HTMLElement>(`[data-id="${CSS.escape(d.id)}"] .tstats`);
    if (stats) stats.textContent = tunnelTraffic(st, langue());
  }
}

export function renderTunnels() {
  const list = $("tunnel-list");
  dernierRendu = empreinteListe();
  // Ce redessin (toutes les 1,5 s, et après un clic) recrée chaque ligne et
  // détruirait le bouton focalisé au clavier ; le filet de dialogues.ts ne
  // mémorise que le focus HORS .modal-backdrop. On note donc la ligne (data-id)
  // et l'action (data-act) du bouton focalisé pour le refocaliser après
  // reconstruction.
  const btnActif = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(
    "#tunnel-list .tunnel-row [data-act]",
  );
  const focalise = btnActif
    ? { id: btnActif.closest<HTMLElement>("[data-id]")?.dataset.id, act: btnActif.dataset.act }
    : null;
  list.innerHTML = "";
  // L'hote d'origine en tete, le reste ensuite : on voit d'abord ce pour
  // quoi on a ouvert la modale, sans perdre la vue d'ensemble.
  const defs = [...tunnels.defs].sort((a, b) => {
    const fa = a.alias === tunnels.focusAlias ? 0 : 1;
    const fb = b.alias === tunnels.focusAlias ? 0 : 1;
    return fa - fb || a.alias.localeCompare(b.alias) || a.bind_port - b.bind_port;
  });
  if (defs.length === 0) {
    const empty = document.createElement("div");
    empty.className = "tunnel-empty";
    empty.textContent = t("tunnels-aucun");
    list.appendChild(empty);
    return;
  }
  for (const d of defs) {
    const st = tunnels.status.get(d.id);
    const running = !!st;
    const alive = !!st?.alive;
    const row = document.createElement("div");
    row.dataset.id = d.id; // repère de la ligne pour refocaliser après un redessin
    row.className = "tunnel-row" + (running ? (alive ? " alive" : " dead") : "");
    row.innerHTML = `<span class="tdot"></span>
      <div class="tmain">
        <div class="ttitle"><span class="tflag"></span><span class="tname"></span></div>
        <div class="tdesc"></div>
        <div class="tstats"></div>
        <div class="terr" hidden></div>
      </div>
      <div class="tacts">
        <button class="tbtn" data-act="toggle"></button>
        <button class="tbtn" data-act="edit" title="${t("snippets-modifier")}">${ic("pencil")}</button>
        <button class="tbtn danger" data-act="delete" title="${t("supprimer")}">${ic("trash")}</button>
      </div>`;
    row.querySelector(".tflag")!.textContent = tunnelFlag(d.kind);
    row.querySelector(".tname")!.textContent = d.name || d.alias;
    const desc = row.querySelector(".tdesc") as HTMLElement;
    desc.textContent = describeTunnel(d);
    desc.title = describeTunnel(d); // la ligne est tronquee si longue
    const stats = row.querySelector(".tstats")!;
    if (st && alive) stats.textContent = tunnelTraffic(st, langue());
    else if (st) stats.textContent = t("tunnels-connexion-perdue");
    else stats.textContent = t("tunnels-arrete");
    const err = row.querySelector(".terr") as HTMLElement;
    if (st?.last_error) {
      err.textContent = `⚠️ ${messageCoeur(st.last_error)}`;
      err.hidden = false;
    } else if (tunnels.erreurs.has(d.id)) {
      // Un tunnel_start en échec ne crée aucune entrée de statut (le cœur renvoie Err avant d'insérer),
      // donc st est absent et #t-error, dans le <details> refermé, reste
      // invisible ; on montre le motif ici, sur la ligne (hors du <details>).
      err.textContent = `⚠️ ${tunnels.erreurs.get(d.id)}`;
      err.hidden = false;
    }
    const busy = tunnels.busy.has(d.id);
    const toggle = row.querySelector('[data-act="toggle"]') as HTMLButtonElement;
    if (busy) {
      // Pendant l'ouverture, « Annuler » : face à un hôte muet (pare-feu en
      // DROP, tarpit), l'attente n'aurait pas d'autre issue. `tunnel_stop` agit
      // pendant l'ouverture : le cœur note l'arrêt et referme le tunnel à son
      // arrivée au lieu de l'installer.
      toggle.dataset.act = "annuler";
      toggle.innerHTML = `${ic("stop")}<span>${t("annuler")}</span>`;
      toggle.className = "tbtn stop labeled";
      toggle.title = t("annuler");
    } else if (alive) {
      toggle.innerHTML = `${ic("stop")}<span>${t("tunnels-arreter")}</span>`;
      toggle.className = "tbtn stop labeled";
    } else {
      toggle.innerHTML = `${ic("refresh")}<span>${t(running ? "tunnels-relancer" : "tunnels-demarrer")}</span>`;
      toggle.className = "tbtn go labeled";
    }
    toggle.addEventListener("click", () => (busy ? tunnelAnnulerOuverture(d) : tunnelToggle(d)));
    // Pendant le démarrage, les trois boutons sont gelés : « Supprimer »
    // laisserait un tunnel fantôme (installé sans ligne pour l'arrêter) et
    // « Modifier » réécrirait une définition dont tunnel_start a déjà pris
    // l'ancienne copie.
    const edit = row.querySelector('[data-act="edit"]') as HTMLButtonElement;
    const del = row.querySelector('[data-act="delete"]') as HTMLButtonElement;
    edit.disabled = busy;
    del.disabled = busy;
    edit.addEventListener("click", () => tunnelEdit(d));
    del.addEventListener("click", () => tunnelDelete(d));
    list.appendChild(row);
  }
  // Refocaliser le bouton qui l'était avant le vidage (cf. commentaire en tête).
  // « Démarrer » et « Annuler » occupent la même place : le focus passe de l'un
  // à l'autre quand l'ouverture commence ou s'arrête. Un bouton désactivé
  // refuse le focus : on l'ignore alors, l'état étant transitoire.
  if (focalise?.id) {
    const ligne = `[data-id="${CSS.escape(focalise.id)}"]`;
    const bascule = focalise.act === "toggle" || focalise.act === "annuler";
    list
      .querySelector<HTMLElement>(
        bascule ? `${ligne} [data-act="toggle"], ${ligne} [data-act="annuler"]` : `${ligne} [data-act="${focalise.act}"]`,
      )
      ?.focus();
  }
}

async function tunnelToggle(d: TunnelDef) {
  const st = tunnels.status.get(d.id);
  if (st?.alive) {
    try {
      await invoke("tunnel_stop", { id: d.id });
      tunnels.erreurs.delete(d.id);
    } catch (e) {
      notifyErreur(tTexte("tunnels-arret-impossible", { e: messageCoeur(e) }));
    }
    await tunnelsRefresh();
    return;
  }
  await tunnelStart(d);
}

/**
 * Demarre un tunnel, avec le meme dialogue de mot de passe qu'un onglet :
 * demande quand le serveur le reclame, redemande sur refus, trois au plus.
 */
async function tunnelStart(d: TunnelDef) {
  const h = state.hosts.find((x) => x.alias === d.alias);
  // La même cible que la boîte de mot de passe d'un onglet, port compris et
  // nettoyée des contrôles et des inversions de direction.
  // Hôte disparu de la configuration : l'alias, avec le port que ssh prendrait
  // (22) ; une boîte de mot de passe dit toujours son port.
  const label = etiquetteHote(h ?? { alias: d.alias, hostname: null, user: null, port: null });
  // Comme pour un onglet : le mot de passe n'est demandé que si le
  // serveur le réclame, jamais avant de l'avoir joint.
  let password: string | null = null;
  let rememberAsked = false;
  tunnels.busy.add(d.id);
  const jeton = {};
  ouvertures.set(d.id, jeton);
  const abandonnee = () => ouvertures.get(d.id) !== jeton;
  renderTunnels();
  try {
    let refuses = 0;
    for (;;) {
      try {
        await invoke("tunnel_start", { id: d.id, password });
        if (abandonnee()) return;
        // Demarrage reussi : on efface un motif d'echec eventuellement colle a
        // la ligne, sinon il resterait affiche sur un tunnel desormais vivant.
        tunnels.erreurs.delete(d.id);
        if (password && rememberAsked && h) {
          await invoke("password_save", {
            alias: h.alias,
            addr: h.hostname ?? h.alias,
            port: h.port,
            user: h.user ?? null,
            password,
          }).catch((e) => {
            // Le tunnel s'ouvre, mais le trousseau a refusé (Secret Service
            // absent, portefeuille verrouillé) : le dire, sinon le mot de passe
            // serait redemandé « sans raison ». Même message que le chemin SSH.
            notifyErreur(tTexte("memorisation-impossible", { e: messageCoeur(e) }));
          });
        }
        return;
      } catch (e) {
        // Ouverture annulée : son échec (« Tunnel arrêté pendant
        // l'ouverture ») est la suite de la demande, pas une erreur à montrer.
        if (abandonnee()) return;
        const msg = String(e);
        const relance = relanceMotDePasse(msg, password !== null);
        if (relance === null) {
          // #t-error vit dans le <details> « Nouveau tunnel », souvent refermé :
          // le motif va sur la ligne du tunnel (.terr) et dans un bandeau.
          const dit = tTexte("tunnels-demarrage-impossible", { e: messageCoeur(msg) });
          tunnels.erreurs.set(d.id, dit);
          notifyErreur(dit);
          return;
        }
        // Trois mots de passe refusés au plus, comme pour un onglet
        // (main.ts, « trois-tentatives ») ; le premier essai, sans saisie, ne
        // compte pas : c'est le serveur qui dit alors qu'il en faut un, ou
        // qu'il refuse le mot de passe mémorisé.
        if (password !== null) refuses++;
        if (refuses >= 3) break;
        const rep = await askPassword(
          label,
          relance.message === null ? undefined : t(relance.message),
          undefined,
          { memoriser: relance.memoriser },
        );
        if (!rep || abandonnee()) return;
        password = rep.password;
        rememberAsked = rep.remember;
      }
    }
    tunnels.erreurs.set(d.id, t("trois-tentatives"));
    notifyErreur(t("trois-tentatives"));
  } finally {
    // Une tentative abandonnée ne touche plus à l'état de la ligne : une
    // nouvelle ouverture a peut-être déjà repris la main.
    if (!abandonnee()) {
      ouvertures.delete(d.id);
      tunnels.busy.delete(d.id);
    }
    await tunnelsRefresh();
  }
}

/** Arrête l'ouverture en cours d'un tunnel et libère sa ligne. Le cœur note l'arrêt et refermera le tunnel
 *  s'il finit par s'ouvrir ; la tentative en cours, privée de son jeton, se
 *  tait à son retour. */
async function tunnelAnnulerOuverture(d: TunnelDef) {
  try {
    await invoke("tunnel_stop", { id: d.id });
  } catch (e) {
    notifyErreur(tTexte("tunnels-arret-impossible", { e: messageCoeur(e) }));
    return;
  }
  ouvertures.delete(d.id);
  tunnels.busy.delete(d.id);
  tunnels.erreurs.delete(d.id);
  renderTunnels();
  await tunnelsRefresh();
}

async function tunnelDelete(d: TunnelDef) {
  const ok = await askConfirm(tTexte("tunnels-supprimer-question", { nom: d.name || describeTunnel(d) }) +
    (tunnels.status.get(d.id)?.alive ? "\n\n" + t("tunnels-actif-sera-coupe") : ""), { ok: t("supprimer") });
  if (!ok) return;
  try {
    await invoke("tunnel_def_delete", { id: d.id });
    tunnels.erreurs.delete(d.id);
    // Enregistrer une fiche ouverte sur lui le recréerait.
    if (($("t-id") as HTMLInputElement).value === d.id) tunnelFormReset();
  } catch (e) {
    notifyErreur(tTexte("suppression-impossible", { e: messageCoeur(e) }));
  }
  await tunnelsRefresh();
  garderClavier();
}

// ----- Formulaire -----

// Calculés à chaque appel, dans la langue courante : une constante de module
// figerait la langue du chargement et écraserait ce qu'appliquerLangue traduit.
function kindHints(): Record<TunnelKind, { hint: string; bind: string; host: string }> {
  return {
    local: {
      hint: t("tunnels-local-hint"),
      bind: t("port-local-d-ecoute"),
      host: t("destination-vue-du-serveur"),
    },
    remote: {
      hint: t("tunnels-distant-hint"),
      bind: t("tunnels-port-serveur"),
      host: t("tunnels-destination-machine"),
    },
    dynamic: {
      hint: t("tunnels-socks-hint"),
      bind: t("tunnels-port-mandataire"),
      host: "",
    },
  };
}

function tunnelKind(): TunnelKind {
  const checked = document.querySelector<HTMLInputElement>('input[name="tkind"]:checked');
  return (checked?.value as TunnelKind) ?? "local";
}

function tunnelSyncKind() {
  const k = kindHints()[tunnelKind()];
  $("t-kind-hint").textContent = k.hint;
  $("t-bind-label").textContent = k.bind;
  $("t-host-label").textContent = k.host;
  $("t-target-row").hidden = tunnelKind() === "dynamic";
  ($("t-bind") as HTMLInputElement).placeholder = tunnelKind() === "dynamic" ? "1080" : "8080";
}

function tunnelFormReset() {
  ($("tunnel-form") as HTMLFormElement).reset();
  ($("t-id") as HTMLInputElement).value = "";
  $("tunnel-form-title").textContent = t("nouveau-tunnel");
  $("t-submit").textContent = t("enregistrer");
  $("t-reset").hidden = true;
  $("t-error").hidden = true;
  if (tunnels.focusAlias) ($("t-alias") as HTMLSelectElement).value = tunnels.focusAlias;
  tunnelSyncKind();
}

function tunnelEdit(d: TunnelDef) {
  ($("t-id") as HTMLInputElement).value = d.id;
  ($("t-alias") as HTMLSelectElement).value = d.alias;
  (document.querySelector(`input[name="tkind"][value="${d.kind}"]`) as HTMLInputElement).checked = true;
  ($("t-bind") as HTMLInputElement).value = String(d.bind_port);
  ($("t-host") as HTMLInputElement).value = d.target_host;
  ($("t-port") as HTMLInputElement).value = d.target_port ? String(d.target_port) : "";
  ($("t-name") as HTMLInputElement).value = d.name;
  $("tunnel-form-title").textContent = tTexte("snippets-modifier-titre", { nom: d.name || describeTunnel(d) });
  $("t-submit").textContent = t("enregistrer-les-modifications");
  $("t-reset").hidden = false;
  ($("tunnel-block") as HTMLDetailsElement).open = true;
  tunnelSyncKind();
  ($("t-bind") as HTMLInputElement).focus();
}

function tunnelFillHosts() {
  const sel = $("t-alias") as HTMLSelectElement;
  const current = sel.value;
  sel.innerHTML = "";
  for (const h of state.hosts) {
    const o = document.createElement("option");
    o.value = h.alias;
    o.textContent = h.alias;
    sel.appendChild(o);
  }
  if (current) sel.value = current;
}

export async function tunnelsOpen(alias?: string) {
  tunnels.focusAlias = alias ?? null;
  tunnelFillHosts();
  tunnelFormReset();
  tunnelsModal().classList.add("open");
  await tunnelsRefresh();
  renderTunnels();
  // Sans tunnel encore defini, le formulaire est la seule chose a faire :
  // on l'ouvre d'office.
  ($("tunnel-block") as HTMLDetailsElement).open = tunnels.defs.length === 0;
  if (tunnels.timer !== null) clearInterval(tunnels.timer);
  tunnels.timer = window.setInterval(tunnelsRefresh, 1500);
}

export function tunnelsClose() {
  tunnelsModal().classList.remove("open");
  if (tunnels.timer !== null) {
    clearInterval(tunnels.timer);
    tunnels.timer = null;
  }
}

// Ouverts depuis une session SSH, les tunnels proposent l'hôte de cet onglet
// plutôt que le premier de la liste. Un onglet de connexion directe n'a pas d'hôte déclaré : rien imposé.
export function hoteDeLOngletActif(): string | undefined {
  const s = state.active === null ? undefined : state.sessions.get(state.active);
  return s && state.hosts.some((h) => h.alias === s.alias) ? s.alias : undefined;
}
$("tunnels-btn").addEventListener("click", () => tunnelsOpen(hoteDeLOngletActif()));
$("t-close").addEventListener("click", tunnelsClose);
$("t-reset").addEventListener("click", tunnelFormReset);
for (const r of document.querySelectorAll('input[name="tkind"]')) {
  r.addEventListener("change", tunnelSyncKind);
}

$("tunnel-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const val = (id: string) => ($(id) as HTMLInputElement).value.trim();
  const err = $("t-error");
  const submit = $("t-submit") as HTMLButtonElement;
  const kind = tunnelKind();
  submit.disabled = true;
  try {
    await invoke("tunnel_def_save", {
      id: val("t-id") || null,
      alias: ($("t-alias") as HTMLSelectElement).value,
      kind,
      bindPort: Number(val("t-bind")),
      targetHost: kind === "dynamic" ? null : val("t-host") || null,
      targetPort: kind === "dynamic" || !val("t-port") ? null : Number(val("t-port")),
      name: val("t-name") || null,
    });
    tunnelFormReset();
    ($("tunnel-block") as HTMLDetailsElement).open = false;
    await tunnelsRefresh();
    renderTunnels();
  } catch (ex) {
    err.textContent = messageCoeur(ex);
    err.hidden = false;
  } finally {
    submit.disabled = false;
  }
});

// Badges de la barre laterale : un rafraichissement initial, puis toutes les
// 5 s UNIQUEMENT s'il existe des tunnels a surveiller (sinon c'est un
// aller-retour IPC gaspille en continu au repos).
void tunnelsRefresh();
window.setInterval(() => {
  if (tunnels.defs.length === 0) return;
  if (!tunnelsModal().classList.contains("open")) void tunnelsRefresh();
}, 5000);
