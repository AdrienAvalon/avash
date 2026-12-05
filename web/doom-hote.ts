// Hôte « doom » : la moitié « page » de l'onglet. Elle charge les données,
// lance le worker où tourne le moteur, lui passe les touches et peint ce
// qu'il rend sur un canevas posé sur le terminal. Chargée à la demande
// seulement : rien de tout cela n'est sur le chemin de démarrage.
import type { Terminal } from "@xterm/xterm";
import { deplacementDoom, toucheDoom } from "./doom-touches";
import { cadrer, HAUTEUR, LARGEUR } from "./doom-rendu";
import type { VersPage, VersWorker } from "./doom-worker";

export type OngletDoom = {
  term: Terminal;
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
  const ecran = el?.querySelector<HTMLElement>(".xterm-screen") ?? null;
  // L'image du moteur, à sa taille d'origine ; `toile` la montre agrandie au
  // point près de l'écran, sans lissage. L'agrandissement est fait ici et non
  // par une règle CSS (`image-rendering`), que les trois moteurs de rendu
  // n'appliquent pas de la même façon à un canevas.
  const tampon = document.createElement("canvas");
  tampon.width = LARGEUR;
  tampon.height = HAUTEUR;
  const encre = tampon.getContext("2d");
  let toile: HTMLCanvasElement | null = null;
  const montrer = () => {
    if (!ecran) return;
    if (!toile) {
      toile = document.createElement("canvas");
      toile.className = "doom-toile";
      toile.style.position = "absolute";
      toile.style.pointerEvents = "none";
      toile.style.zIndex = "5";
      ecran.appendChild(toile);
    }
    const c = cadrer(ecran.clientWidth, ecran.clientHeight);
    const dpr = window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
    const l = Math.max(1, Math.round(c.largeur * dpr)), h = Math.max(1, Math.round(c.hauteur * dpr));
    if (toile.width !== l || toile.height !== h) {
      toile.width = l;
      toile.height = h;
    }
    toile.style.left = `${c.gauche}px`;
    toile.style.top = `${c.haut}px`;
    toile.style.width = `${c.largeur}px`;
    toile.style.height = `${c.hauteur}px`;
    const ctx = toile.getContext("2d");
    if (!ctx) return;
    ctx.imageSmoothingEnabled = false;
    ctx.drawImage(tampon, 0, 0, l, h);
  };
  const peindre = (data: ArrayBuffer) => {
    encre?.putImageData(new ImageData(new Uint8ClampedArray(data), LARGEUR, HAUTEUR), 0, 0);
    montrer();
  };
  el?.addEventListener("keydown", surTouche, true);
  el?.addEventListener("keyup", surTouche, true);
  el?.addEventListener("focusout", relacher);
  // Une partie immobile (menu) n'envoie plus d'image : la fenêtre
  // redimensionnée, la dernière est replacée et redessinée.
  const taille = term.onResize(montrer);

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
        term.write("\x1b[?1049h\x1b[?25l\x1b[2J");
        pret();
      } else if (m.t === "pixels") {
        // Compteur lu par la suite de bout en bout.
        if (el) el.dataset.images = String(++images);
        peindre(m.data);
        // L'accusé part une fois l'image à l'écran, pas avant.
        requestAnimationFrame(accuser);
      } else {
        arreter();
        term.write("\x1b[0m\x1b[?1049l\x1b[?25h");
        o.surFin(m.propre);
        echec(new Error("doom"));
      }
    };
    envoyer({ t: "init", wad }, [wad]);
  });
  return arreter;
}
