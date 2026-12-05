// Hôte « doom » : le moteur tourne ici, dans un worker. Il n'a ni page, ni
// pont vers le cœur d'Avash (`invoke` n'existe pas dans un worker), ni
// fichiers : son disque est en mémoire et disparaît avec lui. Il reçoit les
// touches et rend du texte de terminal, ou les mêmes cellules en pixels quand
// l'hôte les peint lui-même (voir doom-rendu.ts).
import creerDoom, { type MoteurDoom } from "./doom/moteur.js";
import { DEPLACEMENT } from "./doom-touches";
import { creerEtatRendu, HAUTEUR, LARGEUR, rendreImage, rendrePixels, type EtatRendu } from "./doom-rendu";

export type VersWorker =
  | { t: "init"; wad: ArrayBuffer; cols: number; rows: number; rapport: number; pixels: boolean }
  | { t: "touche"; enfoncee: boolean; code: number }
  | { t: "taille"; cols: number; rows: number; rapport: number }
  | { t: "recu" };
export type VersPage =
  | { t: "pret" }
  | { t: "image"; s: string }
  /** L'image en pixels (`l` x `2 h`), et sa place dans le terminal, en cellules. */
  | { t: "pixels"; data: ArrayBuffer; l: number; h: number; x0: number; y0: number }
  | { t: "fin"; propre: boolean };

const porte = self as unknown as {
  postMessage(m: VersPage, transfert?: Transferable[]): void;
  onmessage: ((e: MessageEvent<VersWorker>) => void) | null;
};

/** Durée d'un tic du jeu : 35 par seconde. */
const TIC_MS = 1000 / 35;
/** Sans accusé de réception depuis ce délai, la page ne regarde plus
 *  l'onglet : la partie se fige au lieu de continuer à l'aveugle. */
const GEL_MS = 400;

let moteur: MoteurDoom | null = null;
let etat: EtatRendu = creerEtatRendu(80, 24);
let pixels = false;
let attente = false;
let dernierEnvoi = 0;
let horloge = 0;
let dernierTour = 0;
let dernierTic = -1;
let fini = false;

function terminer(e: unknown) {
  fini = true;
  // `exit(0)` du moteur (Quitter dans le menu) remonte comme une exception.
  const statut = (e as { status?: unknown } | null)?.status;
  porte.postMessage({ t: "fin", propre: statut === 0 });
}

function tour() {
  if (fini || !moteur) return;
  const maintenant = performance.now();
  const gele = attente && maintenant - dernierEnvoi > GEL_MS;
  if (!gele) {
    // Un retard (page occupée, onglet réveillé) ne se rattrape pas d'un bloc.
    horloge += Math.min(maintenant - dernierTour, 100);
    const tic = Math.floor(horloge / TIC_MS);
    if (tic > dernierTic) {
      dernierTic = tic;
      try {
        moteur._avash_tick(Math.floor(horloge));
      } catch (e) {
        terminer(e);
        return;
      }
      if (!attente) {
        const p = moteur._avash_ecran() >> 2;
        const ecran = moteur.HEAPU32.subarray(p, p + LARGEUR * HAUTEUR);
        let envoye = false;
        if (pixels) {
          const data = rendrePixels(ecran, etat)?.buffer;
          if (data) {
            porte.postMessage({ t: "pixels", data, l: etat.l, h: etat.h, x0: etat.x0, y0: etat.y0 }, [data]);
            envoye = true;
          }
        } else {
          const s = rendreImage(ecran, etat);
          if (s !== "") {
            porte.postMessage({ t: "image", s });
            envoye = true;
          }
        }
        if (envoye) {
          attente = true;
          dernierEnvoi = maintenant;
        }
      }
    }
  }
  dernierTour = maintenant;
  setTimeout(tour, 6);
}

porte.onmessage = (ev) => {
  const m = ev.data;
  if (m.t === "init") {
    pixels = m.pixels;
    etat = creerEtatRendu(m.cols, m.rows, m.rapport);
    void creerDoom({ print: () => {}, printErr: () => {} }).then((mot) => {
      try {
        mot.FS.writeFile("/doom.wad", new Uint8Array(m.wad));
        mot._avash_demarrer();
      } catch (e) {
        terminer(e);
        return;
      }
      moteur = mot;
      dernierTour = performance.now();
      porte.postMessage({ t: "pret" });
      tour();
    }, terminer);
  } else if (m.t === "touche") {
    if (m.code >= DEPLACEMENT) moteur?._avash_deplacement(m.enfoncee ? 1 : 0, m.code - DEPLACEMENT);
    else moteur?._avash_touche(m.enfoncee ? 1 : 0, m.code);
  } else if (m.t === "taille") {
    etat = creerEtatRendu(m.cols, m.rows, m.rapport);
  } else {
    attente = false;
  }
};
