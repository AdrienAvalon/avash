/**
 * Écriture ordonnée vers le PTY d'un onglet.
 *
 * Tauri traite les commandes asynchrones en parallèle, sur plusieurs fils :
 * deux `invoke("pty_write")` rapprochés peuvent se doubler avant le canal SSH,
 * et une commande arriver mélangée (« echo » devenu « ehco ») sous charge.
 *
 * Un seul envoi est en vol par onglet ; ce qui arrive pendant ce temps est
 * mis bout à bout et part d'un bloc à la fin de l'envoi en cours. L'ordre est
 * tenu, et une rafale (collage, frappe rapide) coûte moins d'appels.
 */
export function creerEcrivainOrdonne(
  envoyer: (data: string, secret: boolean) => Promise<unknown>,
  surErreur: (e: unknown) => void,
): (data: string, secret?: boolean) => void {
  // Des segments plutôt qu'une seule chaîne : un secret injecté par
  // l'application (mot de passe tapé à la place de l'utilisateur) ne doit
  // jamais partir fondu dans une frappe ordinaire, sans quoi le journal de
  // session marquerait la frappe voisine ou ne marquerait pas le secret
  // (`pty_write` reçoit `secret`). Seuls des segments
  // voisins de même nature sont mis bout à bout.
  const enAttente: { data: string; secret: boolean }[] = [];
  let enVol = false;

  const vider = async () => {
    enVol = true;
    while (enAttente.length > 0) {
      const { data, secret } = enAttente.shift()!;
      try {
        await envoyer(data, secret);
      } catch (e) {
        surErreur(e);
      }
    }
    enVol = false;
  };

  return (data: string, secret = false) => {
    const dernier = enAttente.at(-1);
    if (dernier && dernier.secret === secret) dernier.data += data;
    else enAttente.push({ data, secret });
    if (!enVol) void vider();
  };
}
