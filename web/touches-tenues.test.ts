import { describe, expect, it } from "vitest";
import { KeysymsParTouche, ToucheTenues } from "./touches-tenues";
import { le16, rdpScancode } from "./filters";
import { messageKeysym } from "./vnc-clavier";

// Construit le message [4] de relâchement d'un scancode RDP, comme le fait rdp.ts.
const relacheRdp = (jeton: string): number[] | null => {
  const sc = rdpScancode(jeton);
  return sc ? [4, ...le16(sc), 0] : null;
};

describe("ToucheTenues : relâcher les touches restées enfoncées", () => {
  it("relacherTout rend un message [4] down=0 par touche tenue, puis se vide", () => {
    // Alt+Tab enfonce des touches côté
    // distant, les keyup partent à l'autre fenêtre. Au blur du canvas, il faut
    // relâcher tout ce qui restait tenu.
    const t = new ToucheTenues(relacheRdp);
    t.enfoncer("KeyA");
    t.enfoncer("ShiftLeft");
    expect(t.relacherTout()).toEqual([
      [4, ...le16(0x1e), 0], // KeyA
      [4, ...le16(0x2a), 0], // ShiftLeft
    ]);
    // Le suivi est vidé : un second appel ne renvoie plus rien.
    expect(t.relacherTout()).toEqual([]);
  });

  it("un_keyup_sans_keydown_n_est_pas_transmis", () => {
    // En VNC, un release fantôme (keysym jamais pressé dans cette session, tel
    // le keyup de Ctrl après un Ctrl+Tab qui atterrit sur le nouveau canvas)
    // doit être filtré : relacher renvoie faux, l'appelant n'envoie rien.
    const t = new ToucheTenues((jeton) => messageKeysym(Number(jeton), false));
    expect(t.relacher("65507")).toBe(false); // 0xffe3 Control_L jamais enfoncé
    t.enfoncer("65507");
    expect(t.relacher("65507")).toBe(true); // enfoncé puis relâché : transmis
    expect(t.relacher("65507")).toBe(false); // déjà relâché : plus rien
  });

  it("une touche non prise en charge n'ajoute pas de message parasite", () => {
    // rdpScancode renvoie null pour un code inconnu : relacherTout ne doit pas
    // pousser de message vide pour lui.
    const t = new ToucheTenues(relacheRdp);
    t.enfoncer("KeyA");
    t.enfoncer("MediaPlayPause"); // aucun scancode
    expect(t.relacherTout()).toEqual([[4, ...le16(0x1e), 0]]);
  });
});

describe("KeysymsParTouche : le relâchement vise le keysym pressé", () => {
  it("une touche relâchée après son modificateur relâche le keysym de l'appui", () => {
    const k = new KeysymsParTouche();
    expect(k.appui("KeyQ", 0x41)).toBe(0x41); // « A », Maj tenue
    expect(k.relache("KeyQ", 0x61)).toBe(0x41); // « a » au relâchement
  });

  it("la répétition automatique garde le keysym du premier appui", () => {
    const k = new KeysymsParTouche();
    k.appui("Digit2", 0x40); // AltGr+2 = @
    expect(k.appui("Digit2", 0xe9)).toBe(0x40);
    expect(k.relache("Digit2", 0xe9)).toBe(0x40);
  });

  it("un relâchement sans appui rend null", () => {
    expect(new KeysymsParTouche().relache("ControlLeft", 0xffe3)).toBeNull();
  });

  it("sans code, le keysym de l'événement sert", () => {
    const k = new KeysymsParTouche();
    expect(k.appui("", 0x61)).toBe(0x61);
    expect(k.relache("", 0x61)).toBe(0x61);
  });

  it("vider oublie les touches tenues", () => {
    const k = new KeysymsParTouche();
    k.appui("KeyQ", 0x41);
    k.vider();
    expect(k.relache("KeyQ", 0x61)).toBeNull();
  });
});
