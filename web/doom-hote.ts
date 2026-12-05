// Hôte « doom » : la moitié « page » de l'onglet. Elle charge les données,
// lance le worker où tourne le moteur, lui passe les touches et écrit dans le
// terminal ce qu'il rend. Chargée à la demande seulement : rien de tout cela
// n'est sur le chemin de démarrage.
import type { Terminal } from "@xterm/xterm";
import { deplacementDoom, toucheDoom } from "./doom-touches";
import type { VersPage, VersWorker } from "./doom-worker";

export type OngletDoom = {
  term: Terminal;
  /** Le terminal est-il dessiné par la page (rendu DOM) ? L'image est alors
   *  peinte sur un canevas posé dessus : y réécrire des milliers de cellules
   *  colorées prend environ 100 ms par image. */
  peindre: boolean;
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
    for (const code of [toucheDoom(e), deplacementDoom(e)]) {
      if (code === null) continue;
      if (e.type === "keydown") {
        if (e.repeat || tenues.has(code)) continue;
        tenues.add(code);
        envoyer({ t: "touche", enfoncee: true, code });
      } else if (tenues.delete(code)) {
        envoyer({ t: "touche", enfoncee: false, code });
      }
    }
  };
  const el = term.element;
  /** Hauteur d'une cellule rapportée à sa largeur, mesurée à l'écran. */
  const rapport = () => {
    const ecran = el?.querySelector(".xterm-screen");
    const l = ecran?.clientWidth ?? 0, h = ecran?.clientHeight ?? 0;
    return l > 0 && h > 0 ? h / term.rows / (l / term.cols) : 2;
  };
  // Le canevas du mode peint : même grille que le texte, un pixel par
  // demi-cellule, agrandi sans lissage.
  const ecran = el?.querySelector<HTMLElement>(".xterm-screen") ?? null;
  let toile: HTMLCanvasElement | null = null;
  const peindre = (m: Extract<VersPage, { t: "pixels" }>) => {
    if (!ecran) return;
    if (!toile) {
      toile = document.createElement("canvas");
      toile.className = "doom-toile";
      toile.style.position = "absolute";
      toile.style.pointerEvents = "none";
      toile.style.imageRendering = "pixelated";
      toile.style.zIndex = "5";
      ecran.appendChild(toile);
    }
    if (toile.width !== m.l || toile.height !== m.h * 2) {
      toile.width = m.l;
      toile.height = m.h * 2;
    }
    const lc = ecran.clientWidth / term.cols, hc = ecran.clientHeight / term.rows;
    toile.style.left = `${(m.x0 - 1) * lc}px`;
    toile.style.top = `${(m.y0 - 1) * hc}px`;
    toile.style.width = `${m.l * lc}px`;
    toile.style.height = `${m.h * hc}px`;
    toile.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(m.data), m.l, m.h * 2), 0, 0);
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
    toile?.remove();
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
      } else if (m.t === "pixels") {
        if (el) el.dataset.images = String(++images);
        peindre(m);
        // L'accusé part une fois l'image à l'écran, pas avant.
        requestAnimationFrame(accuser);
      } else {
        arreter();
        term.write("\x1b[0m\x1b[?1049l\x1b[?25h");
        o.surFin(m.propre);
        echec(new Error("doom"));
      }
    };
    envoyer({ t: "init", wad, cols: term.cols, rows: term.rows, rapport: rapport(), pixels: o.peindre }, [wad]);
  });
  return arreter;
}
