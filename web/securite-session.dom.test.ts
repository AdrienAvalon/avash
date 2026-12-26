// @vitest-environment jsdom
// Barre d'état de sécurité d'une session. Elle ne
// doit rien affirmer que le cœur n'ait établi, distinguer le premier contact
// d'un hôte connu, et ne jamais interpréter comme HTML ce qui vient de
// l'échange avec le serveur.
import { describe, it, expect, vi, beforeAll } from "vitest";

vi.mock("./main", () => ({ renderHosts: vi.fn() }));

import { rendreBarreSecurite, rendreBarreVncClair, type SecuriteSession } from "./securite-session";
import type { Session } from "./etat";
import { setLangue } from "./i18n";

// La langue par défaut suit celle du navigateur simulé : la fixer rend les
// libellés attendus indépendants du poste.
beforeAll(() => setLangue("fr"));

const etabli: SecuriteSession = {
  cle_hote: "connue",
  algorithme_cle_hote: "ssh-ed25519",
  empreinte_cle_hote: "SHA256:abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG",
  echange_de_cles: "curve25519-sha256",
  chiffrement: "chacha20-poly1305@openssh.com",
  integrite: null,
  authentification: "cle",
};

function session(partiel: Partial<Session>): Session {
  return { id: 1, alias: "web-1", etat: "live", closed: false, ...partiel } as Session;
}

function barre(): HTMLElement {
  const el = document.createElement("div");
  el.hidden = true;
  return el;
}

describe("barre d'état de sécurité", () => {
  it("reste_masquee_sans_session_ssh", () => {
    const b = barre();
    rendreBarreSecurite(b, null);
    expect(b.hidden).toBe(true);
    rendreBarreSecurite(b, session({ serie: true, securite: etabli }));
    expect(b.hidden).toBe(true);
    expect(b.childElementCount).toBe(0);
    // Un shell du poste : aucune poignée de main à montrer.
    rendreBarreSecurite(b, session({ securite: etabli }));
    expect(b.hidden).toBe(false);
    rendreBarreSecurite(b, session({ local: true, securite: etabli }));
    expect(b.hidden).toBe(true);
    expect(b.childElementCount).toBe(0);
  });

  it("montre_ce_que_la_poignee_de_main_a_etabli", () => {
    const b = barre();
    rendreBarreSecurite(b, session({ securite: etabli }));
    expect(b.hidden).toBe(false);
    expect(b.classList.contains("premier-contact")).toBe(false);
    expect(b.querySelector(".bs-cle")!.textContent).toBe("Clé d'hôte connue");
    const texte = b.textContent!;
    expect(texte).toContain("ssh-ed25519 SHA256:abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG");
    expect(texte).toContain("curve25519-sha256");
    expect(texte).toContain("chacha20-poly1305@openssh.com");
    expect(b.querySelector(".bs-auth")!.textContent).toBe("Authentifié par clé");
  });

  it("signale_le_premier_contact_au_lieu_de_le_confondre_avec_un_hote_connu", () => {
    const b = barre();
    rendreBarreSecurite(b, session({ securite: { ...etabli, cle_hote: "premier-contact" } }));
    expect(b.classList.contains("premier-contact")).toBe(true);
    expect(b.querySelector(".bs-cle")!.textContent).toContain("Premier contact");
    // Revenir sur un hôte connu doit lever l'alerte : la classe ne colle pas.
    rendreBarreSecurite(b, session({ securite: etabli }));
    expect(b.classList.contains("premier-contact")).toBe(false);
  });

  it("nomme_le_rebond_appris_a_l_instant_meme_si_la_cible_est_connue", () => {
    // Un rebond vu pour la première fois se signale, pas seulement la cible.
    const el = barre();
    rendreBarreSecurite(el, session({ securite: { ...etabli, rebonds_premier_contact: ["bastion.exemple:22"] } }));
    expect(el.classList.contains("premier-contact")).toBe(true);
    expect(el.querySelector(".bs-cle")?.textContent).toBe("Premier contact avec le rebond bastion.exemple:22");
    expect(el.textContent).not.toContain("Clé d'hôte connue");
  });

  it("n_affirme_pas_cle_connue_quand_le_coeur_ne_l_a_pas_dit", () => {
    // Seul un état établi s'affiche « Clé d'hôte connue », jamais un état
    // absent.
    const el = barre();
    rendreBarreSecurite(el, session({ securite: { ...etabli, cle_hote: null } }));
    expect(el.textContent).not.toContain("Clé d'hôte connue");
    expect(el.querySelector(".bs-cle")?.textContent).toBe("Clé d'hôte : état non rapporté");
  });

  it("donne_l_empreinte_entiere_en_infobulle", () => {
    // L'empreinte se tronque en premier dans une fenêtre étroite : l'infobulle
    // la porte en entier.
    const el = barre();
    rendreBarreSecurite(el, session({ securite: etabli }));
    expect((el.querySelector(".bs-empreinte") as HTMLElement).title).toContain(etabli.empreinte_cle_hote);
  });

  it("n_affiche_un_code_d_integrite_que_s_il_est_employe", () => {
    const b = barre();
    rendreBarreSecurite(b, session({ securite: etabli }));
    expect(b.textContent).not.toContain("hmac");
    rendreBarreSecurite(
      b,
      session({ securite: { ...etabli, chiffrement: "aes256-ctr", integrite: "hmac-sha2-256-etm@openssh.com" } }),
    );
    expect(b.textContent).toContain("hmac-sha2-256-etm@openssh.com");
  });

  it("n_affirme_rien_avant_que_la_session_soit_etablie", () => {
    const b = barre();
    rendreBarreSecurite(b, session({ etat: "connecting", securite: etabli }));
    expect(b.querySelector(".bs-cle")).toBeNull();
    expect(b.textContent).toBe("Connexion en cours…");
    rendreBarreSecurite(b, session({ etat: "closed", closed: true, securite: etabli }));
    expect(b.querySelector(".bs-cle")).toBeNull();
    // Vivante mais sans état relevé (le cœur n'a pas répondu) : pas d'invention.
    rendreBarreSecurite(b, session({ securite: null }));
    expect(b.querySelector(".bs-cle")).toBeNull();
  });

  it("dit_qu_un_bureau_vnc_est_ouvert_sans_chiffrement_puis_l_oublie", () => {
    const b = barre();
    rendreBarreVncClair(b);
    expect(b.hidden).toBe(false);
    expect(b.classList.contains("non-chiffre")).toBe(true);
    expect(b.querySelector(".bs-cle")!.textContent).toBe("Session VNC non chiffrée");
    expect(b.querySelector<HTMLElement>(".bs-cle")!.title).toContain("DES faible");
    expect(b.textContent).toContain("presse-papiers");
    expect(b.textContent).toContain("tunnel SSH, puis 127.0.0.1");
    // L'onglet suivant (session SSH, ou rien) ne garde pas l'alerte.
    rendreBarreSecurite(b, session({ securite: etabli }));
    expect(b.classList.contains("non-chiffre")).toBe(false);
    expect(b.textContent).not.toContain("VNC");
    rendreBarreVncClair(b);
    rendreBarreSecurite(b, null);
    expect(b.hidden).toBe(true);
    expect(b.classList.contains("non-chiffre")).toBe(false);
  });

  it("n_interprete_pas_en_html_ce_qui_vient_du_serveur", () => {
    const b = barre();
    rendreBarreSecurite(b, session({ securite: { ...etabli, chiffrement: '<img src=x onerror="document.title=1">' } }));
    expect(b.querySelector("img")).toBeNull();
    expect(b.textContent).toContain("<img src=x");
  });

  // Empreinte, échange de clés et chiffrement se lisent en entier ailleurs que
  // dans l'infobulle.
  it("details_deplie_la_barre_et_le_choix_tient_d_un_rendu_a_l_autre", () => {
    const b = barre();
    rendreBarreSecurite(b, session({ securite: etabli }));
    const bouton = () => b.querySelector<HTMLButtonElement>(".bs-deplier")!;
    expect(bouton().textContent).toBe("Détails");
    expect(bouton().getAttribute("aria-expanded")).toBe("false");
    expect(b.classList.contains("deplie")).toBe(false);
    bouton().click();
    expect(b.classList.contains("deplie")).toBe(true);
    expect(bouton().textContent).toBe("Replier");
    expect(bouton().getAttribute("aria-expanded")).toBe("true");
    // Un autre onglet, puis le retour : la barre reste dépliée.
    rendreBarreSecurite(b, session({ id: 2, securite: etabli }));
    expect(b.classList.contains("deplie")).toBe(true);
    expect(bouton().getAttribute("aria-expanded")).toBe("true");
    // Avant l'établissement, rien à déplier.
    rendreBarreSecurite(b, session({ etat: "connecting" }));
    expect(b.classList.contains("deplie")).toBe(false);
    expect(b.querySelector(".bs-deplier")).toBeNull();
    rendreBarreSecurite(b, session({ securite: etabli }));
    bouton().click();
    expect(b.classList.contains("deplie")).toBe(false);
  });
});
