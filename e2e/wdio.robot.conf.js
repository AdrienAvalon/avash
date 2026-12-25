// Le robot (robot/robot.spec.js) : même application et même bac à sable que la
// suite bout en bout, mais des gestes tirés au hasard. Lancé par
// scripts/robot.sh, jamais par `npm test`.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { config as base } from "./wdio.conf.js";
import { TEMOIN } from "./robot/temoin.js";

export const config = {
  ...base,
  specs: ["./robot/robot.spec.js"],
  exclude: [],
  mochaOpts: { ...base.mochaOpts, timeout: Number(process.env.ROBOT_DELAI_MS ?? 3_600_000) },
  // Les blocs que rien ne doit toucher se posent avant le lancement.
  beforeSession: async (...args) => {
    const f = join(process.env.AVASH_E2E_SANDBOX, ".ssh", "config");
    await base.beforeSession(...args);
    writeFileSync(f, `${TEMOIN.tete}${readFileSync(f, "utf8")}${TEMOIN.pied}`);
  },
};
