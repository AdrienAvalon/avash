import { defineConfig } from "vitest/config";

export default defineConfig({
  root: ".",
  build: {
    outDir: "dist",
    // WebKitGTK et WebView2 récents gèrent l'ESNext : pas de transpilation legacy
    // inutile → bundle plus petit et JS plus rapide à parser/exécuter.
    target: "esnext",
    // Le gain de taille au build ne vaut pas le coût de recalcul gzip à chaque
    // compilation (app locale, pas servie sur réseau).
    reportCompressedSize: false,
  },
  server: { port: 5173, strictPort: true },
  test: { setupFiles: ["./minuteurs-de-test.ts"] },
});
