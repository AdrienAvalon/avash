// Hôte « doom » : la moitié « page » de l'onglet. Elle charge les données,
// lance le worker où tourne le moteur, lui passe les touches et écrit dans le
// terminal ce qu'il rend. Chargée à la demande seulement : rien de tout cela
// n'est sur le chemin de démarrage.
import type { Terminal } from "@xterm/xterm";
import { toucheDoom } from "./doom-touches";
import type { VersPage, VersWorker } from "./doom-worker";

export type OngletDoom = {
  term: Terminal;
  /** Le terminal affiche-t-il les couleurs vraies (voir doom-rendu.ts) ? */
  vraies: boolean;
  /** L'onglet est-il sous les yeux ? Sinon la partie se fige. */
  visible: () => boolean;
  /** Une fenêtre de l'application couvre-t-elle le terminal ? */
  couvert: () => boolean;
  /** Le moteur s'est arrêté (menu Quitter, ou erreur). */
  surFin: (propre: boolean) => void;
};

/** Lance une partie dans le terminal ; rend de quoi l'arrêter. */
export async function lancerDoom(o: OngletDoom): Promise<() => void> {
  const { term } = o;
  const reponse = await fetch(new URL("./doom/doom.wad", import.meta.url));
  if (!reponse.ok) throw new Error(`doom.wad : ${reponse.status}`);
  const wad = await reponse.arrayBuffer();
  const worker = new Worker(new URL("./doom-worker.ts", import.meta.url), { type: "module" });
  const envoyer = (m: VersWorker, transfert: Transferable[] = []) => worker.postMessage(m, transfert);
  let arrete = false;
  let veille = 0;
  let images = 0;
  const tenues = new Set<number>();

  const accuser = () => {
    if (arrete) return;
    if (o.visible()) envoyer({ t: "recu" });
    else veille = window.setTimeout(accuser, 250);
  };
  const relacher = () => {
    for (const code of tenues) envoyer({ t: "touche", enfoncee: false, code });
    tenues.clear();
  };
  const surTouche = (e: KeyboardEvent) => {
    if (o.couvert()) return;
    const code = toucheDoom(e);
    if (code === null) return;
    if (e.type === "keydown") {
      if (e.repeat || tenues.has(code)) return;
      tenues.add(code);
      envoyer({ t: "touche", enfoncee: true, code });
    } else if (tenues.delete(code)) {
      envoyer({ t: "touche", enfoncee: false, code });
    }
  };
  const el = term.element;
  /** Hauteur d'une cellule rapportée à sa largeur, mesurée à l'écran. */
  const rapport = () => {
    const ecran = el?.querySelector(".xterm-screen");
    const l = ecran?.clientWidth ?? 0, h = ecran?.clientHeight ?? 0;
    return l > 0 && h > 0 ? h / term.rows / (l / term.cols) : 2;
  };
  el?.addEventListener("keydown", surTouche, true);
  el?.addEventListener("keyup", surTouche, true);
  el?.addEventListener("focusout", relacher);
  const taille = term.onResize(({ cols, rows }) => envoyer({ t: "taille", cols, rows, rapport: rapport() }));

  const arreter = () => {
    if (arrete) return;
    arrete = true;
    clearTimeout(veille);
    worker.terminate();
    taille.dispose();
    el?.removeEventListener("keydown", surTouche, true);
    el?.removeEventListener("keyup", surTouche, true);
    el?.removeEventListener("focusout", relacher);
  };

  await new Promise<void>((pret, echec) => {
    worker.onerror = (e) => {
      arreter();
      echec(new Error(e.message || "worker"));
    };
    worker.onmessage = (ev: MessageEvent<VersPage>) => {
      const m = ev.data;
      if (m.t === "pret") {
        // Écran secondaire : la partie ne laisse rien dans l'historique.
        term.write("\x1b[?1049h\x1b[?25l");
        pret();
      } else if (m.t === "image") {
        // Compteur lu par la suite de bout en bout : un rendu WebGL ne laisse
        // aucun texte à lire dans la page.
        if (el) el.dataset.images = String(++images);
        term.write(m.s, accuser);
      } else {
        arreter();
        term.write("\x1b[0m\x1b[?1049l\x1b[?25h");
        o.surFin(m.propre);
        echec(new Error("doom"));
      }
    };
    envoyer({ t: "init", wad, cols: term.cols, rows: term.rows, rapport: rapport(), vraies: o.vraies }, [wad]);
  });
  return arreter;
}
