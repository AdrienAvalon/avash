// Snippets : liste, formulaire, flux d'envoi (variables puis cibles).

import { invoke } from "@tauri-apps/api/core";
import { ic } from "./icons";
import { libelleSur, snippetPreview, snippetVars, renderSnippet, resultatEnvoi, type Snippet } from "./filters";
import { $, state } from "./etat";
import { askConfirm, garderClavier } from "./dialogues";
import { focusSession } from "./main";
import { sessionProtegee } from "./protection";
import { collageAValider } from "./collage";
import { notify, notifyErreur } from "./notifications";
import { pluriel, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

// ---------- Snippets ----------

type OpenSession = { id: number; label: string };

const snip = {
  list: [] as Snippet[],
  focusId: null as string | null,
};
export const snippetsModal = () => $("snippets-modal");

async function snippetsRefresh() {
  try {
    snip.list = await invoke<Snippet[]>("snippet_list");
  } catch (e) {
    $("sn-error").textContent = messageCoeur(e);
    $("sn-error").hidden = false;
    return;
  }
  renderSnippets();
}

function renderSnippets() {
  const list = $("snippet-list");
  list.innerHTML = "";
  if (snip.list.length === 0) {
    const empty = document.createElement("div");
    empty.className = "snippet-empty";
    empty.textContent = t("snippets-aucun");
    list.appendChild(empty);
    return;
  }
  for (const sn of [...snip.list].sort((a, b) => a.name.localeCompare(b.name))) {
    const nVars = snippetVars(sn.command).length;
    const row = document.createElement("div");
    row.className = "snippet-row";
    row.innerHTML = `<div class="smain">
        <div class="sname"><span class="snm"></span></div>
        <div class="scmd"></div>
      </div>
      <div class="sacts">
        <button class="tbtn go" data-act="send" title="${t("envoyer-2")}">${ic("play")}</button>
        <button class="tbtn" data-act="edit" title="${t("snippets-modifier")}">${ic("pencil")}</button>
        <button class="tbtn danger" data-act="delete" title="${t("supprimer")}">${ic("trash")}</button>
      </div>`;
    row.querySelector(".snm")!.textContent = sn.name;
    if (nVars > 0) {
      const b = document.createElement("span");
      b.className = "svar";
      // Pluriel par clé, jamais par concaténation : sinon l'anglais hériterait
      // du « s » posé sur la forme française.
      b.textContent = tTexte(pluriel(nVars) ? "snippets-var-n" : "snippets-var-1", { n: nVars });
      row.querySelector(".sname")!.appendChild(b);
    }
    row.querySelector(".scmd")!.textContent = snippetPreview(sn.command);
    row.querySelector('[data-act="send"]')!.addEventListener("click", () => snippetSendFlow(sn));
    row.querySelector('[data-act="edit"]')!.addEventListener("click", () => snippetEdit(sn));
    row.querySelector('[data-act="delete"]')!.addEventListener("click", () => snippetDelete(sn));
    list.appendChild(row);
  }
}

// ----- Formulaire -----

function snippetFormReset() {
  ($("snippet-form") as HTMLFormElement).reset();
  ($("sn-id") as HTMLInputElement).value = "";
  ($("sn-run") as HTMLInputElement).checked = true;
  $("snippet-form-title").textContent = t("nouveau-snippet");
  $("sn-submit").textContent = t("enregistrer");
  $("sn-reset").hidden = true;
  $("sn-error").hidden = true;
  snippetSyncVars();
}

function snippetSyncVars() {
  const vars = snippetVars(($("sn-command") as HTMLTextAreaElement).value);
  $("sn-vars").textContent = vars.length
    ? tTexte("snippets-variables", { liste: vars.map((v) => `{{${v}}}`).join(", ") })
    : "";
}

function snippetEdit(sn: Snippet) {
  ($("sn-id") as HTMLInputElement).value = sn.id;
  ($("sn-name") as HTMLInputElement).value = sn.name;
  ($("sn-command") as HTMLTextAreaElement).value = sn.command;
  ($("sn-run") as HTMLInputElement).checked = sn.run;
  $("snippet-form-title").textContent = tTexte("snippets-modifier-titre", { nom: sn.name });
  $("sn-submit").textContent = t("enregistrer-les-modifications");
  $("sn-reset").hidden = false;
  ($("snippet-block") as HTMLDetailsElement).open = true;
  snippetSyncVars();
  ($("sn-name") as HTMLInputElement).focus();
}

async function snippetDelete(sn: Snippet) {
  if (!(await askConfirm(tTexte("snippets-supprimer-question", { nom: sn.name }), { ok: t("supprimer") }))) return;
  try {
    await invoke("snippet_delete", { id: sn.id });
    // Enregistrer une fiche ouverte sur lui le recréerait.
    if (($("sn-id") as HTMLInputElement).value === sn.id) snippetFormReset();
    await snippetsRefresh();
    garderClavier();
  } catch (e) {
    notifyErreur(tTexte("suppression-impossible", { e: messageCoeur(e) }));
  }
}

async function snippetsOpen() {
  snippetFormReset();
  snippetsModal().classList.add("open");
  await snippetsRefresh();
  ($("snippet-block") as HTMLDetailsElement).open = snip.list.length === 0;
}
export function snippetsClose() { snippetsModal().classList.remove("open"); }

$("snippets-btn").addEventListener("click", snippetsOpen);
$("sn-close").addEventListener("click", snippetsClose);
$("sn-reset").addEventListener("click", snippetFormReset);
$("sn-command").addEventListener("input", snippetSyncVars);

$("snippet-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const err = $("sn-error");
  const submit = $("sn-submit") as HTMLButtonElement;
  submit.disabled = true;
  try {
    await invoke("snippet_save", {
      id: ($("sn-id") as HTMLInputElement).value || null,
      name: ($("sn-name") as HTMLInputElement).value.trim(),
      command: ($("sn-command") as HTMLTextAreaElement).value,
      run: ($("sn-run") as HTMLInputElement).checked,
      category: null,
    });
    snippetFormReset();
    ($("snippet-block") as HTMLDetailsElement).open = false;
    await snippetsRefresh();
  } catch (ex) {
    err.textContent = messageCoeur(ex);
    err.hidden = false;
  } finally {
    submit.disabled = false;
  }
});

// ----- Flux d'envoi : variables puis cibles -----

let sendCtx: { snippet: Snippet; sessions: OpenSession[] } | null = null;

async function snippetSendFlow(sn: Snippet) {
  let sessions: OpenSession[];
  try {
    sessions = await invoke<OpenSession[]>("open_sessions");
  } catch {
    sessions = [];
  }
  if (sessions.length === 0) {
    // En bandeau : `sn-error` est dans le bloc replié du formulaire.
    notify(t("snippets-ouvre-session"), "attention");
    return;
  }
  sendCtx = { snippet: sn, sessions };
  $("send-title").textContent = sn.name;
  ($("send-run") as HTMLInputElement).checked = sn.run;

  // Champs pour chaque variable.
  const varsBox = $("send-vars");
  varsBox.innerHTML = "";
  for (const v of snippetVars(sn.command)) {
    // Le nom de variable vient du snippet : on le pose via le DOM (dataset,
    // textContent) et jamais via innerHTML, pour qu'un « " » ou « > » dans un
    // nom ne casse pas l'attribut.
    const label = document.createElement("label");
    const span = document.createElement("span");
    span.textContent = v;
    const input = document.createElement("input");
    input.spellcheck = false;
    input.dataset.var = v;
    label.append(span, input);
    varsBox.appendChild(label);
  }

  // Cibles : toujours nommées, même seules, et seule l'active est cochée. Une
  // session unique peut être derrière un onglet terminé ou un bureau.
  const targets = $("send-targets");
  targets.innerHTML = "";
  for (const se of sessions) {
    const label = document.createElement("label");
    const coche = document.createElement("input");
    coche.type = "checkbox";
    coche.dataset.sid = String(se.id);
    coche.checked = se.id === state.active;
    const nom = document.createElement("span");
    nom.textContent = se.label;
    label.append(coche, nom);
    if (cibleProtegee(se.id)) {
      const marque = document.createElement("span");
      marque.className = "protege";
      marque.textContent = t("dossier-protege");
      label.append(marque);
    }
    targets.appendChild(label);
  }

  updateSendPreview();
  $("send-error").hidden = true;
  $("send-modal").classList.add("open");
  setTimeout(() => (varsBox.querySelector("input") as HTMLInputElement | null)?.focus(), 30);
}

function currentVars(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const i of $("send-vars").querySelectorAll<HTMLInputElement>("input[data-var]")) {
    out[i.dataset.var!] = i.value;
  }
  return out;
}

function updateSendPreview() {
  if (!sendCtx) return;
  $("send-preview").textContent = renderSnippet(sendCtx.snippet.command, currentVars());
}

$("send-vars").addEventListener("input", updateSendPreview);
$("send-cancel").addEventListener("click", () => $("send-modal").classList.remove("open"));
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && $("send-modal").classList.contains("open")) {
    // La touche s'arrête ici, comme pour confirm/ask/pass : sans cela, le
    // gestionnaire d'Échap de menu-hote fermerait aussi snippets-modal, restée
    // derrière send-modal.
    e.stopImmediatePropagation();
    $("send-modal").classList.remove("open");
  }
});

const cibleProtegee = (id: number): boolean => {
  const s = state.sessions.get(id);
  return s !== undefined && sessionProtegee(s);
};

/** Le programme au premier plan de cette session sait-il recevoir un collage ? */
const collageEncadre = (id: number): boolean => state.sessions.get(id)?.term.modes?.bracketedPasteMode === true;

/** Un envoi qui s'exécute sur plusieurs serveurs, ou en plusieurs lignes, se
 *  confirme dès qu'un serveur protégé en fait partie. */
async function envoiConfirme(ids: number[], commande: string, executer: boolean): Promise<boolean> {
  const lignes = collageAValider(commande);
  const proteges = ids.filter(cibleProtegee).map((id) => libelleSur(state.sessions.get(id)!.alias));
  if (proteges.length === 0 || !(lignes || (executer && ids.length > 1))) {
    // « Ne pas exécuter » ne tient que par le collage encadré. Sans lui (équipement
    // réseau, BusyBox), chaque ligne s'exécute en arrivant.
    if (!executer && lignes && ids.some((id) => !collageEncadre(id))) {
      return askConfirm(t("envoi-lignes-executees"), { ok: t("envoyer-2"), apercu: commande });
    }
    return true;
  }
  return askConfirm(
    ids.length === 1
      ? t("envoi-protege-lignes")
      : tTexte(pluriel(proteges.length) ? "envoi-proteges-noms" : "envoi-protege-nom", { noms: proteges.join(", ") }),
    {
      titre: ids.length === 1
        ? tTexte("envoi-protege-question", { nom: proteges[0] })
        : tTexte("envoi-multiple-question", { n: ids.length }),
      ok: t("envoyer-2"),
      apercu: commande,
    },
  );
}

/** Un envoi à la fois : deux soumissions rapprochées (double-clic, Entrée)
 *  lanceraient la commande deux fois sur chaque serveur. */
let envoiEnCours = false;

$("send-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (!sendCtx || envoiEnCours) return;
  const command = renderSnippet(sendCtx.snippet.command, currentVars());
  const run = ($("send-run") as HTMLInputElement).checked;
  const ids = [...$("send-targets").querySelectorAll<HTMLInputElement>("input:checked")].map((i) => Number(i.dataset.sid));
  if (ids.length === 0) {
    $("send-error").textContent = t("snippets-session-requise");
    $("send-error").hidden = false;
    return;
  }
  envoiEnCours = true;
  const bouton = $("send-submit") as HTMLButtonElement;
  bouton.disabled = true;
  try {
    if (!(await envoiConfirme(ids, command, run))) return;
    // Les marques du collage encadré ne vont qu'à qui les comprend : ailleurs,
    // elles s'écriraient dans la commande.
    let n = 0;
    for (const encadre of run ? [false] : [true, false]) {
      const cibles = run ? ids : ids.filter((id) => collageEncadre(id) === encadre);
      if (cibles.length > 0) n += await invoke<number>("snippet_send", { sessionIds: cibles, command, run, collageEntreCrochets: encadre });
    }
    // `snippet_send` ignore sans erreur une cible fermée entre-temps et rend le
    // compte réellement atteint : un envoi nul ou partiel doit se dire.
    const res = resultatEnvoi(n, ids.length);
    if (res.etat === "aucune") {
      // Toutes les cibles cochées ont été fermées pendant la saisie des
      // variables : rien n'est parti. On garde la modale ouverte, on le dit, et
      // on ne déplace pas le focus (aucun onglet vivant où aller).
      $("send-error").textContent = t("snippets-aucune-session-atteinte");
      $("send-error").hidden = false;
      return;
    }
    $("send-modal").classList.remove("open");
    snippetsClose();
    if (res.etat === "partiel") {
      notify(tTexte("snippets-envoye-partiel", { n: res.n, total: res.total }), "info");
    }
    // Retour à la première cible ENCORE VIVANTE, pas `ids[0]` : l'utilisateur a
    // pu fermer cet onglet à la main pendant la saisie (closeSession fait
    // `state.sessions.delete`), et focusSession poserait alors `state.active`
    // sur un onglet fantôme.
    const cible = ids.find((id) => state.sessions.has(id));
    if (cible !== undefined) focusSession(cible);
  } catch (ex) {
    $("send-error").textContent = messageCoeur(ex);
    $("send-error").hidden = false;
  } finally {
    envoiEnCours = false;
    bouton.disabled = false;
  }
});
