import { describe, expect, it } from "vitest";
import { appuisMac, codeIsoMac, FiltreCtrlAltGrWindows, keysymDe, messageKeysym } from "./vnc-clavier";

const ev = (key: string, code = "") => ({ key, code });

describe("keysym VNC d'un événement clavier", () => {
  it("un caractère imprimable est son point de code, quel que soit le clavier", () => {
    // « a » sur un AZERTY vient du code KeyQ : le keysym reste « a ».
    expect(keysymDe(ev("a", "KeyQ"))).toBe(0x61);
    expect(keysymDe(ev("A", "KeyQ"))).toBe(0x41);
    expect(keysymDe(ev(" ", "Space"))).toBe(0x20);
    // Latin-1 tel quel : « é » vaut 0xe9.
    expect(keysymDe(ev("é", "Digit2"))).toBe(0xe9);
    // Au-delà, le préfixe Unicode des keysyms X11.
    expect(keysymDe(ev("€", "KeyE"))).toBe(0x01000000 + 0x20ac);
    expect(keysymDe(ev("😀", "KeyE"))).toBe(0x01000000 + 0x1f600);
  });

  it("les touches sans caractère ont leur keysym X11", () => {
    expect(keysymDe(ev("Enter", "Enter"))).toBe(0xff0d);
    expect(keysymDe(ev("Backspace", "Backspace"))).toBe(0xff08);
    expect(keysymDe(ev("Escape", "Escape"))).toBe(0xff1b);
    expect(keysymDe(ev("ArrowLeft", "ArrowLeft"))).toBe(0xff51);
    expect(keysymDe(ev("Delete", "Delete"))).toBe(0xffff);
    expect(keysymDe(ev("F1", "F1"))).toBe(0xffbe);
    expect(keysymDe(ev("F12", "F12"))).toBe(0xffc9);
    expect(keysymDe(ev("F36", "F36"))).toBeNull();
  });

  it("les modificateurs distinguent la gauche de la droite, et AltGr existe", () => {
    expect(keysymDe(ev("Shift", "ShiftLeft"))).toBe(0xffe1);
    expect(keysymDe(ev("Shift", "ShiftRight"))).toBe(0xffe2);
    expect(keysymDe(ev("Control", "ControlRight"))).toBe(0xffe4);
    expect(keysymDe(ev("Alt", "AltLeft"))).toBe(0xffe9);
    expect(keysymDe(ev("AltGraph", "AltRight"))).toBe(0xfe03);
    expect(keysymDe(ev("Meta", "MetaLeft"))).toBe(0xffeb);
  });

  it("le pavé numérique envoie ses propres keysyms", () => {
    expect(keysymDe(ev("7", "Numpad7"))).toBe(0xffb7);
    expect(keysymDe(ev("+", "NumpadAdd"))).toBe(0xffab);
    expect(keysymDe(ev("Enter", "NumpadEnter"))).toBe(0xff8d);
    // Pavé sans Verr.Num : les flèches, comme les autres.
    expect(keysymDe(ev("ArrowUp", "Numpad8"))).toBe(0xff52);
  });

  it("une touche morte ou inconnue ne produit rien", () => {
    expect(keysymDe(ev("Dead", "Quote"))).toBeNull();
    expect(keysymDe(ev("Unidentified", ""))).toBeNull();
  });

  it("le message [14] porte le keysym en petit-boutiste sur quatre octets", () => {
    expect(messageKeysym(0xff0d, true)).toEqual([14, 0x0d, 0xff, 0, 0, 1, 0, 0]);
    expect(messageKeysym(0x01000000 + 0x1f600, false)).toEqual([14, 0x00, 0xf6, 0x01, 0x01, 0, 0, 0]);
    expect(messageKeysym(0xffea, true, 0xe038)).toEqual([14, 0xea, 0xff, 0, 0, 1, 0x38, 0xe0]);
  });
});

// Un banc d'essai qui capte ce que le filtre décide vraiment d'émettre et pilote
// son minuteur à la main (pas d'horloge réelle dans les tests).
function banc(actif = true) {
  const emis: Array<{ key: string; enfonce: boolean }> = [];
  let cb: (() => void) | null = null;
  const filtre = new FiltreCtrlAltGrWindows(
    actif,
    (e, enfonce) => emis.push({ key: e.key, enfonce }),
    (c) => { cb = c; return 1 as unknown as ReturnType<typeof setTimeout>; },
    () => { cb = null; },
  );
  return { emis, filtre, minuteur: () => { const c = cb; cb = null; c?.(); } };
}

describe("filtre Ctrl+AltGr de Windows pour le clavier VNC", () => {
  it("n'émet pas le Control synthétique qui précède AltGr (« @ » = AltGr+0)", () => {
    // Séquence Windows/WebView2 exacte pour « @ » sur AZERTY. Le Control_L
    // synthétique ne doit jamais partir, sinon le serveur voit Ctrl+@ (NUL).
    const { emis, filtre } = banc();
    filtre.traiter({ key: "Control", code: "ControlLeft" }, true);
    filtre.traiter({ key: "AltGraph", code: "AltRight" }, true);
    filtre.traiter({ key: "@", code: "Digit0" }, true);
    filtre.traiter({ key: "@", code: "Digit0" }, false);
    filtre.traiter({ key: "AltGraph", code: "AltRight" }, false);
    filtre.traiter({ key: "Control", code: "ControlLeft" }, false); // keyup jumeau, avalé
    expect(emis.some((m) => m.key === "Control")).toBe(false);
    expect(emis).toEqual([
      { key: "AltGraph", enfonce: true },
      { key: "@", enfonce: true },
      { key: "@", enfonce: false },
      { key: "AltGraph", enfonce: false },
    ]);
  });

  it("émet un Ctrl gauche tapé seul quand le minuteur se déclenche", () => {
    // Aucun AltGraph ne suit : après le délai, le Ctrl retenu doit bien partir,
    // puis son relâchement.
    const { emis, filtre, minuteur } = banc();
    filtre.traiter({ key: "Control", code: "ControlLeft" }, true);
    expect(emis).toEqual([]); // encore retenu
    minuteur();
    filtre.traiter({ key: "Control", code: "ControlLeft" }, false);
    expect(emis).toEqual([
      { key: "Control", enfonce: true },
      { key: "Control", enfonce: false },
    ]);
  });

  it("émet le Ctrl gauche avant une frappe qui n'est pas AltGraph (Ctrl+C)", () => {
    // Une vraie combinaison Ctrl+C : le Ctrl retenu doit précéder le « c ».
    const { emis, filtre } = banc();
    filtre.traiter({ key: "Control", code: "ControlLeft" }, true);
    filtre.traiter({ key: "c", code: "KeyC" }, true);
    expect(emis).toEqual([
      { key: "Control", enfonce: true },
      { key: "c", enfonce: true },
    ]);
  });

  it("inactif (Linux ou RDP), tout passe tel quel sans retenir le Control", () => {
    const { emis, filtre } = banc(false);
    filtre.traiter({ key: "Control", code: "ControlLeft" }, true);
    filtre.traiter({ key: "AltGraph", code: "AltRight" }, true);
    expect(emis).toEqual([
      { key: "Control", enfonce: true },
      { key: "AltGraph", enfonce: true },
    ]);
  });
});

describe("poste macOS", () => {
  it("rend un appui complet à Verr. Maj et aux lettres tapées sous Cmd", () => {
    const e = (code: string, metaKey = false) => ({ code, metaKey });
    expect(appuisMac(e("CapsLock"), true)).toEqual([true, false]);
    expect(appuisMac(e("CapsLock"), false)).toEqual([true, false]);
    expect(appuisMac(e("KeyC", true), true)).toEqual([true, false]);
    expect(appuisMac(e("KeyC", true), false)).toEqual([]);
    expect(appuisMac(e("MetaLeft", true), true)).toEqual([true]);
    expect(appuisMac(e("KeyC"), false)).toEqual([false]);
  });
});

describe("perte du clavier pendant AltGr", () => {
  it("n'avale pas le Ctrl suivant", () => {
    const vus: string[] = [];
    const f = new FiltreCtrlAltGrWindows(true, (e, on) => vus.push(`${e.code}${on ? "+" : "-"}`), () => 0 as never, () => {});
    f.traiter({ key: "Control", code: "ControlLeft" }, true);
    f.traiter({ key: "AltGraph", code: "AltRight" }, true);
    f.oublier();
    f.traiter({ key: "Control", code: "ControlLeft" }, true);
    f.traiter({ key: "Control", code: "ControlLeft" }, false);
    expect(vus).toEqual(["AltRight+", "ControlLeft+", "ControlLeft-"]);
  });
});

describe("clavier ISO d'Apple", () => {
  it("le caractère tranche entre la touche sous Échap et celle à gauche de W", () => {
    expect(codeIsoMac(ev("<", "Backquote"))).toBe("IntlBackslash");
    expect(codeIsoMac(ev("@", "IntlBackslash"))).toBe("Backquote");
    expect(codeIsoMac(ev("`", "Backquote"))).toBe("Backquote");
    expect(codeIsoMac(ev("<", "IntlBackslash"))).toBe("IntlBackslash");
    expect(codeIsoMac(ev("a", "KeyQ"))).toBe("KeyQ");
  });
});

describe("raccourcis avec Cmd", () => {
  it("un modificateur tenu sous Cmd garde son appui et son relâchement", () => {
    for (const code of ["ShiftLeft", "ControlLeft", "AltRight", "MetaLeft"]) {
      expect(appuisMac({ code, metaKey: true }, true)).toEqual([true]);
      expect(appuisMac({ code, metaKey: true }, false)).toEqual([false]);
    }
    expect(appuisMac({ code: "KeyS", metaKey: true }, true)).toEqual([true, false]);
    expect(appuisMac({ code: "KeyS", metaKey: true }, false)).toEqual([]);
  });
});
