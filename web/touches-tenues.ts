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

/** VNC : le keysym envoyé à l'appui de chaque touche physique (`code`).
 *
 *  Le keysym se calcule depuis `e.key`, qui dépend des modificateurs à
 *  l'instant de l'événement : la même touche donne « A » à l'appui (Maj
 *  tenue) et « a » au relâchement si Maj a été lâchée entre-temps. Le
 *  relâchement doit viser le keysym pressé, sans quoi la touche reste
 *  enfoncée côté serveur. On retient donc, par touche physique, ce qui a
 *  été envoyé (comme noVNC). Sans `code` (certains claviers virtuels), on
 *  s'en remet au keysym de l'événement. */
export class KeysymsParTouche {
  private readonly parCode = new Map<string, number>();

  /** Keysym à envoyer pour l'appui : celui de l'appui en cours si la touche
   *  est déjà tenue (répétition automatique). */
  appui(code: string, keysym: number): number {
    if (!code) return keysym;
    const deja = this.parCode.get(code);
    if (deja !== undefined) return deja;
    this.parCode.set(code, keysym);
    return keysym;
  }

  /** Keysym à relâcher : celui envoyé à l'appui de la même touche physique,
   *  ou `null` si elle n'a pas été pressée dans cette session. */
  relache(code: string, keysym: number | null): number | null {
    if (!code) return keysym;
    const k = this.parCode.get(code);
    this.parCode.delete(code);
    return k ?? null;
  }

  /** Tout a été relâché (perte du focus) : plus rien n'est tenu. */
  vider(): void {
    this.parCode.clear();
  }
}
