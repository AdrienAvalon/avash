// La place des avis sous une fenêtre ouverte : un avis s'affiche au-dessus de
// tout, en bas à droite, et couvrirait les boutons de la fenêtre. Elle se
// décale donc au-dessus de lui, et défile s'il ne lui reste pas assez de haut.

const FENETRES = ".modal-backdrop, .palette-backdrop";

/** Pose le suivi ; rend de quoi l'arrêter. `--avis` est la hauteur réservée,
 *  que `.modal-backdrop`, `.modal` et la palette retranchent (index.html). */
export function garderLaPlaceDesAvis(zone: HTMLElement): () => void {
  const racine = document.documentElement;
  let reservee = 0;
  const placer = (): void => {
    const ouverte = [...document.querySelectorAll(FENETRES)].some((f) => f.classList.contains("open"));
    if (!ouverte) reservee = 0;
    // La place ne se rend qu'à la fermeture : un avis qui part de lui-même
    // ferait redescendre le bouton sous le pointeur, au moment du clic.
    else if (zone.childElementCount > 0) reservee = Math.max(reservee, Math.ceil(window.innerHeight - zone.getBoundingClientRect().top));
    if (reservee > 0) racine.style.setProperty("--avis", `${reservee}px`);
    else racine.style.removeProperty("--avis");
  };
  const ouvertures = new MutationObserver(placer);
  for (const f of document.querySelectorAll(FENETRES)) ouvertures.observe(f, { attributes: true, attributeFilter: ["class"] });
  const avis = new MutationObserver(placer);
  avis.observe(zone, { childList: true });
  // Mesurée dans une grande fenêtre, la place écraserait la boîte d'une petite.
  const remesurer = (): void => {
    reservee = 0;
    placer();
  };
  window.addEventListener("resize", remesurer);
  placer();
  return () => {
    ouvertures.disconnect();
    avis.disconnect();
    window.removeEventListener("resize", remesurer);
  };
}
