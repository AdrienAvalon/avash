// Import de sessions depuis PuTTY et MobaXterm.
//
// Le cœur lit et propose ; ici on montre, on laisse cocher et renommer, puis
// on écrit d'un coup. Un hôte déjà déclaré qui vise le même serveur est
// proposé décoché, avec le nom sous lequel il existe.

import { invoke } from "@tauri-apps/api/core";
import { type Host } from "./filters";
import { $ } from "./etat";
import { notify, notifyErreur } from "./notifications";
import { type Avis, direAvis } from "./avis";
import { loadHosts } from "./main";
import { pluriel, t, tTexte } from "./i18n";
import { messageCoeur, messageNomme } from "./messages-coeur";

type Candidat = {
  source: "putty" | "mobaxterm";
  nom_origine: string;
  host: Host & { folder: string; identity_file?: string | null };
  ppk: string | null;
  remarques: string[];
  doublon: string | null;
};
type Bureau = {
  source: "putty" | "mobaxterm";
  nom_origine: string;
  name: string;
  host: string;
  port: number;
  user: string;
  folder: string;
  doublon: string | null;
};
type Bilan = { candidats: Candidat[]; bureaux: Bureau[]; ignorees: number; consultes: string[] };
type BilanApply = { hotes: number; bureaux: number; cles_converties: number; avertissements: string[]; alertes?: { alias: string; avis: Avis }[] };

let candidats: Candidat[] = [];
let bureaux: Bureau[] = [];

const modal = () => $("import-modal");
const liste = () => $("import-list");

function rendre(bilan: Bilan) {
  candidats = bilan.candidats;
  bureaux = bilan.bureaux;
  const consultes = $("import-consultes");
  consultes.textContent = bilan.consultes.length
    ? tTexte("import-consulte", { liste: bilan.consultes.join(" · ") })
    : t("import-aucun-emplacement");
  const l = liste();
  l.innerHTML = "";
  if (candidats.length === 0 && bureaux.length === 0) {
    l.innerHTML = `<div class="empty">${t("import-aucune-session")}</div>`;
  }
  candidats.forEach((c, i) => {
    const port = c.host.port ?? 22;
    const cible = `${c.host.user ? c.host.user + "@" : ""}${c.host.hostname ?? "?"}:${port}`;
    const dossier = c.host.folder ? ` · ${t("import-dossier")} ${c.host.folder}` : "";
    const cle = c.host.identity_file ? ` · ${t("import-cle")} ${c.host.identity_file}` : "";
    const row = ligneImport({
      id: `import-c-${i}`, doublon: c.doublon, nomOrigine: c.nom_origine, nom: c.host.alias, libelleNom: t("alias"),
      source: c.source === "putty" ? "PuTTY" : "MobaXterm", detail: `${c.nom_origine} → ${cible}${dossier}${cle}`,
      remarques: c.remarques,
    });
    row.dataset.alias = c.host.alias;
    l.appendChild(row);
  });
  bureaux.forEach((b, i) => {
    const cible = `${b.user ? b.user + "@" : ""}${b.host}:${b.port}`;
    const dossier = b.folder ? ` · ${t("import-dossier")} ${b.folder}` : "";
    const row = ligneImport({
      id: `import-b-${i}`, doublon: b.doublon, nomOrigine: b.nom_origine, nom: b.name, libelleNom: t("nom"),
      source: `RDP · ${b.source === "putty" ? "PuTTY" : "MobaXterm"}`, detail: `${b.nom_origine} → ${cible}${dossier}`,
      remarques: [],
    });
    row.dataset.bureau = b.name;
    l.appendChild(row);
  });
  const bilanEl = $("import-bilan");
  const parties: string[] = [];
  if (bilan.ignorees > 0) parties.push(tTexte(pluriel(bilan.ignorees) ? "import-ignorees" : "import-ignoree", { n: bilan.ignorees }));
  bilanEl.textContent = parties.join(" ");
  majBouton();
}

/** Une ligne de la liste, construite par `textContent` : tous ces textes
 *  viennent d'un fichier écrit par un autre outil (sessions PuTTY, un
 *  `MobaXterm.ini` reçu), et aucun ne doit devenir du balisage. */
function ligneImport(o: {
  id: string; doublon: string | null; nomOrigine: string; nom: string; libelleNom: string;
  source: string; detail: string; remarques: string[];
}): HTMLElement {
  const row = document.createElement("div");
  row.className = "import-row" + (o.doublon ? " doublon" : "");
  const coche = document.createElement("input");
  coche.type = "checkbox";
  coche.id = o.id;
  coche.checked = !o.doublon;
  coche.setAttribute("aria-label", `${t("importer")} ${o.nomOrigine}`);
  const label = document.createElement("label");
  label.className = "import-alias";
  label.htmlFor = o.id;
  const saisie = document.createElement("input");
  saisie.type = "text";
  saisie.value = o.nom;
  saisie.setAttribute("aria-label", o.libelleNom);
  saisie.spellcheck = false;
  const source = document.createElement("span");
  source.className = "import-source";
  source.textContent = o.source;
  label.append(saisie, source);
  const detail = document.createElement("div");
  detail.className = "import-detail";
  detail.textContent = o.detail;
  row.append(coche, label, detail);
  const remarques = o.remarques.map(messageCoeur);
  if (o.doublon) remarques.unshift(tTexte("import-doublon", { alias: o.doublon }));
  for (const r of remarques) {
    const el = document.createElement("div");
    el.className = "import-remarque";
    el.textContent = r;
    row.appendChild(el);
  }
  return row;
}

function selection(): { hosts: { host: Candidat["host"]; ppk: string | null }[]; bureaux: Omit<Bureau, "doublon">[] } {
  const rows = [...liste().querySelectorAll<HTMLElement>(".import-row")];
  const coche = (row: HTMLElement) => row.querySelector<HTMLInputElement>("input[type=checkbox]")!.checked;
  const saisie = (row: HTMLElement) => row.querySelector<HTMLInputElement>("input[type=text]")!.value.trim();
  const hosts = rows.slice(0, candidats.length).flatMap((row, i) =>
    coche(row) ? [{ host: { ...candidats[i].host, alias: saisie(row) }, ppk: candidats[i].ppk }] : []);
  const retenus = rows.slice(candidats.length).flatMap((row, i) => {
    if (!coche(row)) return [];
    const { source, nom_origine, name, host, port, user, folder } = bureaux[i];
    return [{ source, nom_origine, name: saisie(row) || name, host, port, user, folder }];
  });
  return { hosts, bureaux: retenus };
}

function majBouton() {
  const sel = selection();
  ($("import-submit") as HTMLButtonElement).disabled = sel.hosts.length + sel.bureaux.length === 0;
}

async function analyser(chemin?: string) {
  liste().innerHTML = `<div class="empty">${t("import-lecture")}</div>`;
  try {
    rendre(await invoke<Bilan>("import_scan", { chemin: chemin ?? null }));
  } catch (e) {
    liste().innerHTML = "";
    $("import-bilan").textContent = "";
    notifyErreur(tTexte("import-impossible", { e: messageCoeur(e) }));
  }
}

async function importOpen() {
  modal().classList.add("open");
  await analyser();
}

function importClose() {
  modal().classList.remove("open");
}

async function importChoisir() {
  let choisi: string | null;
  try {
    // Un fichier (MobaXterm.ini, .mxtsessions) ou un dossier (sessions PuTTY) :
    // le sélecteur natif ne propose pas les deux à la fois. La boîte est
    // ouverte par le natif, qui retient le chemin choisi : l'analyse n'en
    // lit pas d'autre.
    choisi = await invoke<string | null>("import_choisir", {
      titreFichier: t("import-titre-fichier"),
      titreDossier: t("import-titre-dossier"),
    });
  } catch (e) {
    notifyErreur(tTexte("selecteur-indisponible", { e: messageCoeur(e) }));
    return;
  }
  if (!choisi) return;
  await analyser(choisi);
}

async function importSubmit() {
  const sel = selection();
  if (sel.hosts.length + sel.bureaux.length === 0) return;
  const btn = $("import-submit") as HTMLButtonElement;
  btn.disabled = true;
  try {
    const bilan = await invoke<BilanApply>("import_apply", { hosts: sel.hosts, bureaux: sel.bureaux });
    importClose();
    const parties = [tTexte(pluriel(bilan.hotes) ? "import-hotes-importes" : "import-hote-importe", { n: bilan.hotes })];
    if (bilan.bureaux > 0) parties.push(tTexte(pluriel(bilan.bureaux) ? "import-bureaux-importes" : "import-bureau-importe", { n: bilan.bureaux }));
    if (bilan.cles_converties > 0) parties.push(tTexte(pluriel(bilan.cles_converties) ? "import-cles-converties-pluriel" : "import-cles-converties", { n: bilan.cles_converties }));
    notify(parties.join(" "), bilan.avertissements.length ? "info" : "succes");
    // Groupés : un import de centaines de sessions empilerait sinon autant de
    // bandeaux, annoncés un à un.
    const av = bilan.avertissements;
    if (av.length > 0) {
      const reste = av.length - 3;
      notifyErreur(av.slice(0, 3).map(messageNomme).join(" · ") + (reste > 0 ? " · " + tTexte(pluriel(reste) ? "import-avertissements-reste-pluriel" : "import-avertissements-reste", { n: reste }) : ""));
    }
    for (const { alias, avis } of (bilan.alertes ?? []).slice(0, 3)) direAvis([avis], alias);
    await loadHosts();
  } catch (e) {
    notifyErreur(tTexte("import-interrompu", { e: messageCoeur(e) }));
  } finally {
    btn.disabled = false;
  }
}

$("import-btn").addEventListener("click", () => void importOpen());
$("import-cancel").addEventListener("click", importClose);
$("import-choisir").addEventListener("click", () => void importChoisir());
$("import-submit").addEventListener("click", () => void importSubmit());
liste().addEventListener("change", majBouton);
liste().addEventListener("input", majBouton);
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && modal().classList.contains("open")) importClose();
});
