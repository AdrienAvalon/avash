// Ce qu'une configuration tenue à la main porte et qu'Avash n'a pas à toucher :
// commentaires, options inconnues de lui, bloc à plusieurs noms, `Match`. Le
// robot vérifie après chaque geste que ces lignes sont toujours là, à l'octet
// près et dans l'ordre.
export const TEMOIN = {
  tete: [
    "# Tenu à la main, ne pas perdre", "ServerAliveInterval 17", "",
    "Host   temoin-a temoin-b   # deux noms", "\tHostName = 10.99.0.1", "  SetEnv CLE=\"avec espace\"", "    # commentaire indenté", "", "",
  ].join("\n"),
  pied: [
    "", "Host *.temoin !non.temoin", "  Compression yes", "", "Match host \"motif.temoin\" exec \"true\"", "  Port 2299", "",
    "Host *", "  ForwardX11 no", "# fin", "",
  ].join("\n"),
};
/** Les lignes à retrouver, vides exclues : leur nombre peut varier. */
export const LIGNES_TEMOIN = `${TEMOIN.tete}\n${TEMOIN.pied}`.split("\n").filter((l) => l.trim() !== "");
