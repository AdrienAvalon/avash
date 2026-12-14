// Crochets racine de Mocha (chargés par `mochaOpts.require`, wdio.conf.js) :
// aucun scénario ne doit provoquer de violation de la politique de sécurité
// du contenu. La CSP refuse sans bruit ce qu'elle bloque (un style en ligne,
// une image, une connexion) : sans ce relevé, une régression ne se verrait
// qu'à l'œil, en perte de mise en forme ou de fonction.
//
// Avant chaque scénario, un écouteur `securitypolicyviolation` est posé dans
// la page (une seule fois par document, reposé si la page a été rechargée) ;
// après, les violations relevées font échouer le scénario, chacune nommée.

/** Pose l'écouteur s'il n'est pas déjà là, et vide le relevé.
 *
 *  Un seul refus est attendu, et mis à part : les éléments <style> que
 *  xterm.js insère dans son terminal (`.xterm`). La CSP les refuse comme tout
 *  style en ligne ; leur texte passe par des feuilles construites
 *  (web/styles-xterm.ts), et un test d'interface vérifie le rendu qui en
 *  dépend (police à chasse fixe, couleurs 24 bits : ssh.spec.js). Quand un
 *  terminal se ferme aussitôt ouvert, l'élément a quitté la page avant que le
 *  refus ne soit signalé, et l'événement vise alors le document : on ne le
 *  reconnaît plus à sa cible. Les insertions de <style> sont donc observées
 *  elles-mêmes : toute insertion hors d'un terminal est relevée, et un refus
 *  `style-src-elem` sans cible n'est admis que s'il n'y en a eu aucune. Tout
 *  autre refus (attribut `style`, image, connexion…) fait échouer le
 *  scénario. */
function poser() {
  if (!Array.isArray(window.__avashViolationsCsp)) {
    window.__avashViolationsCsp = [];
    const decrire = (el) =>
      `<${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${typeof el.className === "string" && el.className ? `.${el.className.trim().split(/\s+/).join(".")}` : ""}>`;
    new MutationObserver((lots) => {
      for (const lot of lots) {
        for (const n of lot.addedNodes) {
          if (!(n instanceof Element)) continue;
          const styles = n instanceof HTMLStyleElement ? [n] : [...n.getElementsByTagName("style")];
          // Le parent de l'insertion (`lot.target`) plutôt que la place
          // actuelle : xterm.js retire parfois ses <style> aussitôt posés (il
          // change de rendu), et l'élément est déjà détaché ici.
          const dansUnTerminal = lot.target instanceof Element && lot.target.closest(".xterm");
          for (const s of styles) {
            if (!dansUnTerminal && !s.closest(".xterm")) window.__avashViolationsCsp.push(`<style> inséré hors d'un terminal : ${decrire(s)} sous ${lot.target instanceof Element ? decrire(lot.target) : "document"}`);
          }
        }
      }
    }).observe(document, { childList: true, subtree: true });
    document.addEventListener("securitypolicyviolation", (e) => {
      const cible = e.target instanceof Element ? e.target : null;
      if (e.effectiveDirective === "style-src-elem" && (cible === null || (cible instanceof HTMLStyleElement && cible.closest(".xterm")))) return;
      window.__avashViolationsCsp.push(
        `${e.effectiveDirective} : ${e.blockedURI || "en ligne"} sur ${cible ? decrire(cible) : "document"}` +
          (e.sourceFile ? ` (${e.sourceFile}:${e.lineNumber})` : "") +
          (e.sample ? ` « ${e.sample.slice(0, 80)} »` : ""),
      );
    });
  }
  window.__avashViolationsCsp.length = 0;
}

/** Rend le relevé et le vide ; `null` si l'écouteur a disparu (page rechargée). */
function relever() {
  if (!Array.isArray(window.__avashViolationsCsp)) return null;
  return window.__avashViolationsCsp.splice(0);
}

export const mochaHooks = {
  async beforeEach() {
    await browser.execute(poser);
  },
  async afterEach() {
    const violations = await browser.execute(relever);
    if (violations && violations.length) {
      throw new Error(`violation(s) de la CSP pendant le scénario :\n- ${violations.join("\n- ")}`);
    }
  },
};
