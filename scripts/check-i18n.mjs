// Checks that every i18n dictionary (global and page-local) has the same keys in `it` and `en`.
// Usage: node scripts/check-i18n.mjs  (exit code 1 on mismatch)
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { join } from "node:path";
import ts from "typescript";

const root = new URL("..", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");

function load(file) {
  const src = readFileSync(file, "utf8");
  const out = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } });
  const module = { exports: {} };
  new Function("module", "exports", "require", out.outputText)(module, module.exports, (m) => {
    if (m === "./it") return load(join(root, "src/i18n/it.ts"));
    return {};
  });
  return module.exports;
}

const pairs = [];
const g = { it: load(join(root, "src/i18n/it.ts")), en: load(join(root, "src/i18n/en.ts")) };
pairs.push(["src/i18n", g.it.it, g.en.en]);
const pagesDir = join(root, "src/pages");
for (const page of readdirSync(pagesDir)) {
  const f = join(pagesDir, page, "messages.ts");
  if (!existsSync(f)) continue;
  const mod = load(f);
  for (const [name, value] of Object.entries(mod)) {
    if (value && typeof value === "object" && value.it && value.en) pairs.push([`${page}:${name}`, value.it, value.en]);
  }
  if (mod.default && mod.default.it) pairs.push([`${page}:default`, mod.default.it, mod.default.en]);
}

let bad = 0;
for (const [name, it, en] of pairs) {
  if (!it || !en) { console.error(`${name}: missing dictionary`); bad++; continue; }
  const a = new Set(Object.keys(it)), b = new Set(Object.keys(en));
  const missingEn = [...a].filter((k) => !b.has(k));
  const missingIt = [...b].filter((k) => !a.has(k));
  const emptyVals = [...a].filter((k) => typeof it[k] === "string" && it[k].trim() === "");
  if (missingEn.length || missingIt.length || emptyVals.length) {
    bad++;
    console.error(`${name}: missing in en: ${missingEn.join(", ") || "-"}; missing in it: ${missingIt.join(", ") || "-"}; empty: ${emptyVals.join(", ") || "-"}`);
  } else {
    console.log(`${name}: ${a.size} keys OK`);
  }
}
process.exit(bad ? 1 : 0);
