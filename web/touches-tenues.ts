// Suivi des touches (et boutons souris) tenus enfoncés dans UNE session de
// bureau distant, pour tout relâcher quand le canvas perd le focus.
//
// Un keyup qui arrive après la perte du focus (Alt+Tab, touche Super,
// Ctrl+Tab) laisserait la touche tenue côté bureau distant : on mémorise ce
// qui est enfoncé pour tout relâcher au blur et à la mise en arrière-plan.

/** Un jeton de touche : `KeyboardEvent.code` en RDP, le keysym (en chaîne) en VNC. */
export class ToucheTenues {
  private readonly tenues = new Set<string>();
  /** Construit le message de relâchement d'un jeton, ou `null` s'il n'a pas de
   *  correspondance (touche non prise en charge par le protocole). */
  private readonly messageRelache: (jeton: string) => number[] | null;

  constructor(messageRelache: (jeton: string) => number[] | null) {
    this.messageRelache = messageRelache;
  }

  /** Marque une touche comme enfoncée dans cette session. */
  enfoncer(jeton: string): void {
    this.tenues.add(jeton);
  }

  /** Retire une touche ; renvoie vrai si elle était bien tenue dans CETTE
   *  session. Faux quand un keyup arrive sans keydown préalable (le keyup de
   *  Ctrl après un Ctrl+Tab atterrit sur le NOUVEAU canvas) : l'appelant ne doit
   *  alors rien transmettre, sinon le serveur VNC reçoit un release fantôme
   *  d'une touche jamais pressée chez lui. */
  relacher(jeton: string): boolean {
    return this.tenues.delete(jeton);
  }

  /** Messages de relâchement pour tout ce qui est tenu, puis vide l'ensemble. */
  relacherTout(): number[][] {
    const msgs: number[][] = [];
    for (const jeton of this.tenues) {
      const m = this.messageRelache(jeton);
      if (m) msgs.push(m);
    }
    this.tenues.clear();
    return msgs;
  }
}
