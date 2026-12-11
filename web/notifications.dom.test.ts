// @vitest-environment jsdom
import { describe, it, expect, beforeEach } from "vitest";
import { notify } from "./notifications";
import { t } from "./i18n";

describe("avis non bloquants", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="toasts"></div>';
  });

  // Une session ouverte sous sécurité dégradée a réussi : l'avis insiste
  // comme une erreur, sans s'intituler « Échec ».
  it("une_mise_en_garde_insiste_sans_se_dire_un_echec", () => {
    notify("Session VNC non chiffrée", "attention");
    const avis = document.querySelector(".toast");
    expect(avis?.querySelector(".titre")?.textContent).toBe(t("notif-attention"));
    expect(t("notif-attention")).not.toBe(t("notif-echec"));
    expect(avis?.getAttribute("role")).toBe("alert");
    expect(avis?.classList.contains("erreur")).toBe(true);
    expect(document.getElementById("toasts")?.getAttribute("aria-live")).toBe("assertive");
  });

  it("une_erreur_garde_son_titre", () => {
    notify("refus", "erreur");
    expect(document.querySelector(".toast .titre")?.textContent).toBe(t("notif-echec"));
  });
});
