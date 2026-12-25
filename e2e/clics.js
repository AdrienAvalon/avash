// Un clic du pilote vise l'élément, pas ce qui le recouvre : un calque invisible
// posé sur la page bloque l'utilisateur et laisse la suite verte. Chaque clic
// et double-clic de la suite vérifie donc d'abord que la souris atteindrait sa
// cible, sur toutes les plateformes.

/** Le temps laissé à ce qui passe : une modale qui se ferme, une liste refaite. */
const PATIENCE_MS = 2000;

/** Ce qui prend la souris au milieu de l'élément, ou null si c'est bien lui.
 *  Jouée dans la page. */
function obstacle(e) {
  // La liste d'un `<select>` est dessinée par le système, hors du document.
  if (e.tagName === "OPTION") return null;
  e.scrollIntoView({ block: "nearest", inline: "nearest" });
  const b = e.getBoundingClientRect();
  if (b.width === 0 || b.height === 0) return "rien : il n'a pas de surface";
  const touche = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
  if (!touche) return "rien : il est hors de la fenêtre";
  // Une case dessinée par son étiquette se coche en cliquant l'étiquette.
  if (e.contains(touche) || touche.closest("label")?.control === e) return null;
  const classes = typeof touche.className === "string" ? touche.className.trim().replace(/\s+/g, ".") : "";
  return `<${touche.tagName.toLowerCase()}${touche.id ? `#${touche.id}` : ""}${classes ? `.${classes}` : ""}>`;
}

/** Lève si la souris n'atteindrait pas l'élément. */
export async function exigerAtteignable(element) {
  const fin = Date.now() + PATIENCE_MS;
  for (;;) {
    const devant = await browser.execute(obstacle, element);
    if (devant === null) return;
    if (Date.now() > fin) {
      throw new Error(`clic impossible à la souris sur « ${element.selector} » : le pointeur y rencontre ${devant}`);
    }
    await browser.pause(100);
  }
}

/** Pose le contrôle sur tous les clics de la session. */
export function surveillerLesClics() {
  for (const geste of ["click", "doubleClick"]) {
    browser.overwriteCommand(geste, async function (origine, ...options) {
      await exigerAtteignable(this);
      return origine(...options);
    }, { attachToElement: true });
  }
}
