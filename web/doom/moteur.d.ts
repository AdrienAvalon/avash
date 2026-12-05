// Types du moteur produit par scripts/doom/construire.sh (emscripten).
export type MoteurDoom = {
  FS: { writeFile(chemin: string, donnees: Uint8Array): void };
  HEAPU32: Uint32Array;
  _avash_demarrer(): void;
  _avash_tick(ms: number): void;
  _avash_touche(enfoncee: number, touche: number): void;
  _avash_deplacement(enfoncee: number, direction: number): void;
  _avash_ecran(): number;
};
export default function creerDoom(options: {
  print?: (s: string) => void;
  printErr?: (s: string) => void;
}): Promise<MoteurDoom>;
