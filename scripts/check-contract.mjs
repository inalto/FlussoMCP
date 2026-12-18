// Type-checks the JSON the Rust backend really produces against src/lib/api/types.ts.
//
//   FLUSSO_CONTRACT_DUMP=target/contract.json cargo test -p flusso-engine --test e2e_real
//   node scripts/check-contract.mjs target/contract.json
//
// The desktop shell writes its own samples (updater states) next to the dump as
// `<name>.desktop.json`; they are checked too when present.
//
// Each sample becomes an object literal annotated with its TypeScript type, so tsc reports
// missing fields, extra fields (excess property checks) and wrong enum strings.
import { existsSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { execFileSync } from "node:child_process";

const dump = process.argv[2] ?? "target/contract.json";
const samples = JSON.parse(readFileSync(dump, "utf8"));
const desktopDump = dump.replace(/\.json$/, "") + ".desktop.json";
if (existsSync(desktopDump)) Object.assign(samples, JSON.parse(readFileSync(desktopDump, "utf8")));
else console.warn(`note: ${desktopDump} not found (run the whole workspace tests to check the desktop samples)`);
const root = resolve(new URL("..", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1"));
const outDir = join(root, "target", "contract-check");
mkdirSync(outDir, { recursive: true });

const typeNames = new Set();
let body = "";
let i = 0;
for (const [type, value] of Object.entries(samples)) {
  for (const m of type.matchAll(/[A-Z][A-Za-z]+/g)) if (m[0] !== "Page") typeNames.add(m[0]);
  body += `// ${type}\nexport const s${i++}: ${type} = ${JSON.stringify(value, null, 2)};\n\n`;
}
const imports = `import type { Page, ${[...typeNames].join(", ")} } from "../../src/lib/api/types";\n\n`;
const file = join(outDir, "check.ts");
writeFileSync(file, imports + body);
const tsc = join(root, "node_modules", "typescript", "bin", "tsc");
try {
  execFileSync(process.execPath, [tsc, "--ignoreConfig", "--noEmit", "--strict", "--skipLibCheck", "--target", "es2022", "--module", "esnext", "--moduleResolution", "bundler", file], { stdio: "inherit" });
  console.log(`contract OK: ${Object.keys(samples).length} sample groups match types.ts`);
} catch {
  console.error(`contract mismatch (see ${file})`);
  process.exit(1);
}
