// Plate-forme de doomgeneric pour l'hôte « doom » d'Avash : aucune fenêtre,
// aucun son, aucun fichier hors de la mémoire du worker. L'hôte appelle
// avash_tick(ms) avec son horloge, lit l'image à avash_ecran() et pousse les
// touches par avash_touche().
#include "doomgeneric.h"
#include "doomkeys.h"
#include "doomstat.h"
#include <emscripten.h>

#define FILE_TOUCHES 64
static unsigned short s_file[FILE_TOUCHES];
static unsigned int s_ecrit = 0, s_lu = 0;
// Horloge du jeu, en millisecondes, avancée par l'hôte : un onglet caché fige
// la partie au lieu de la laisser courir.
static uint32_t s_horloge = 0;

void DG_Init(void) {}
void DG_DrawFrame(void) {}
// Le moteur « dort » en attendant le tic suivant : rien ne peut dormir dans
// un worker, l'horloge avance à la place et l'attente se termine toujours.
void DG_SleepMs(uint32_t ms) { s_horloge += ms ? ms : 1; }
uint32_t DG_GetTicksMs(void) { return s_horloge; }
void DG_SetWindowTitle(const char *title) { (void)title; }

int DG_GetKey(int *pressed, unsigned char *key) {
  if (s_lu == s_ecrit) return 0;
  unsigned short k = s_file[s_lu];
  s_lu = (s_lu + 1) % FILE_TOUCHES;
  *pressed = k >> 8;
  *key = k & 0xFF;
  return 1;
}

EMSCRIPTEN_KEEPALIVE void avash_touche(int enfoncee, int touche) {
  unsigned int suivant = (s_ecrit + 1) % FILE_TOUCHES;
  if (suivant == s_lu) return; // file pleine : la touche est perdue
  s_file[s_ecrit] = (unsigned short)(((enfoncee ? 1 : 0) << 8) | (touche & 0xFF));
  s_ecrit = suivant;
}

// Déplacement par la position des touches (ZQSD en AZERTY, WASD en QWERTY) :
// avancer, tourner à gauche, reculer, tourner à droite ; puis les deux touches
// au-dessus, pas à gauche et pas à droite. Menu ouvert, ces touches ne
// sont que des lettres (nom d'une sauvegarde) : rien ne part. Le relâchement
// passe toujours, pour ne jamais laisser une direction enfoncée.
EMSCRIPTEN_KEEPALIVE void avash_deplacement(int enfoncee, int direction) {
  static const unsigned char touches[6] = {KEY_UPARROW,   KEY_LEFTARROW, KEY_DOWNARROW,
                                           KEY_RIGHTARROW, KEY_STRAFE_L,  KEY_STRAFE_R};
  if (direction < 0 || direction > 5) return;
  if (enfoncee && menuactive) return;
  avash_touche(enfoncee, touches[direction]);
}

EMSCRIPTEN_KEEPALIVE void avash_demarrer(void) {
  static char *argv[] = {"doom", "-iwad", "/doom.wad", 0};
  doomgeneric_Create(3, argv);
}

EMSCRIPTEN_KEEPALIVE void avash_tick(uint32_t ms) {
  if (ms > s_horloge) s_horloge = ms;
  doomgeneric_Tick();
}

EMSCRIPTEN_KEEPALIVE pixel_t *avash_ecran(void) { return DG_ScreenBuffer; }
