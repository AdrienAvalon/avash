// Le cadre rouge d'une session protégée, et le mot qui l'accompagne en tête :
// la couleur seule ne dirait rien à qui la distingue mal.

import { $, state } from "./etat";
import { dossierBureau, dossierProtege, sessionProtegee } from "./protection";
import { rdpSessions } from "./rdp";

/** Pose le cadre sur la zone, ou sur le volet qui tient la session. */
export function majCadres(): void {
  const zone = $("terminal");
  const poser = (conteneur: HTMLElement | null | undefined, protege: boolean) => {
    const volet = conteneur?.parentElement;
    if (volet?.classList.contains("volet")) volet.classList.toggle("protege", protege);
  };
  let active = false;
  for (const [id, s] of state.sessions) {
    const protege = !s.serie && sessionProtegee(s);
    poser(s.term.element?.parentElement, protege);
    if (id === state.active) active = protege;
  }
  for (const [id, r] of rdpSessions) {
    const protege = dossierProtege(dossierBureau(r.hostId));
    poser(r.canvas.parentElement, protege);
    if (id === state.active) active = protege;
  }
  zone.classList.toggle("protege", active && !zone.classList.contains("partage"));
}

/** Le dossier du bureau actif s'il est protégé, pour l'en-tête. */
export function bureauProtegeActif(): string | null {
  const r = state.active === null ? undefined : rdpSessions.get(state.active);
  if (!r || r.etat === "closed") return null;
  const dossier = dossierBureau(r.hostId);
  return dossierProtege(dossier) ? dossier : null;
}
