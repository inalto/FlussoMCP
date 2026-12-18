// Builds `latest.json` (the manifest read by the in-app updater) from the signed update
// packages attached to a GitHub release, uploads it, and optionally publishes the release.
//
// Why a separate step: the four release builds run in parallel. Letting each tauri-action job
// read-modify-write `latest.json` on the release races (one job can overwrite the platforms
// another one just added). Here one job, after all builds, assembles the whole manifest from
// the `.sig` assets, refuses to continue if a platform is missing, and only then publishes the
// draft release, so `releases/latest/download/latest.json` is never half-written.
//
// Before anything is published it also checks what the app will check, so a release that every
// client would reject never becomes "latest":
// - the tag is `v` + the version in package.json (the version the CLI signs into each package);
// - for each platform exactly one package is signed for that version (stale assets of a
//   reused release with another version are ignored);
// - every chosen package verifies against the public key in src-tauri/tauri.conf.json (a
//   TAURI_SIGNING_PRIVATE_KEY secret that does not match the key shipped in the app fails here).
//
//   GITHUB_TOKEN=... node scripts/updater-manifest.mjs --repo owner/name --release-id 123 [--publish]
//   node scripts/updater-manifest.mjs --self-test
//
// Platform keys follow the updater: `{os}-{arch}` and `{os}-{arch}-{bundle}`.
import { createHash, createPublicKey, verify as cryptoVerify } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

/** Update packages, in the order they are looked up. */
export const PLATFORMS = [
  { keys: ["windows-x86_64", "windows-x86_64-nsis"], label: "Windows x64 (NSIS)", match: /(?:x64|x86_64|amd64)[-_]setup\.exe$/i },
  { keys: ["darwin-aarch64", "darwin-aarch64-app"], label: "macOS Apple Silicon", match: /(?:aarch64|arm64).*\.app\.tar\.gz$/i },
  { keys: ["darwin-x86_64", "darwin-x86_64-app"], label: "macOS Intel", match: /(?:x64|x86_64).*\.app\.tar\.gz$/i },
  { keys: ["linux-x86_64", "linux-x86_64-appimage"], label: "Linux x64 (AppImage)", match: /(?:amd64|x86_64).*\.AppImage$/i },
];

/** Added when present: an MSI install updates with the MSI (not with the NSIS setup). */
export const OPTIONAL_PLATFORMS = [{ keys: ["windows-x86_64-msi"], label: "Windows x64 (MSI)", match: /(?:x64|x86_64)_en-US\.msi$/i }];

// ---------------------------------------------------------------------------------------------
// minisign (the format of the Tauri updater signatures), verification only
// ---------------------------------------------------------------------------------------------

/** The `.sig` asset / manifest `signature` is the base64 of the minisign signature file. */
function signatureLines(signatureB64) {
  const text = Buffer.from(signatureB64.trim(), "base64").toString("utf8");
  const lines = text.split("\n").map((l) => l.replace(/\r$/, ""));
  if (lines.length < 4 || !lines[2].startsWith("trusted comment: ")) throw new Error("not a minisign signature");
  return lines;
}

/** Trusted comment fields (`timestamp:…\tfile:…\tversion:…`), as the updater reads them. */
export function trustedFields(signatureB64) {
  const comment = signatureLines(signatureB64)[2].slice("trusted comment: ".length);
  return new Map(
    comment
      .split("\t")
      .map((f) => [f.slice(0, f.indexOf(":")), f.slice(f.indexOf(":") + 1)])
      .filter(([k]) => k),
  );
}

function ed25519Key(raw) {
  return createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x: Buffer.from(raw).toString("base64url") }, format: "jwk" });
}

/**
 * Verifies `data` against a Tauri/minisign signature and public key (both base64 of the
 * minisign text files, as in latest.json and tauri.conf.json). Throws on any mismatch.
 */
export function verifySignature(data, signatureB64, pubkeyB64) {
  const pubLines = Buffer.from(pubkeyB64.trim(), "base64").toString("utf8").split("\n");
  const pub = Buffer.from((pubLines[1] ?? "").trim(), "base64");
  if (pub.length !== 42 || pub.subarray(0, 2).toString() !== "Ed") throw new Error("unsupported public key");
  const lines = signatureLines(signatureB64);
  const sig = Buffer.from(lines[1].trim(), "base64");
  if (sig.length !== 74) throw new Error("malformed signature");
  const alg = sig.subarray(0, 2).toString();
  if (alg !== "Ed" && alg !== "ED") throw new Error(`unsupported signature algorithm ${alg}`);
  if (!sig.subarray(2, 10).equals(pub.subarray(2, 10))) {
    throw new Error(
      `signed with key ${sig.subarray(2, 10).toString("hex").toUpperCase()}, the app trusts ${pub.subarray(2, 10).toString("hex").toUpperCase()}: TAURI_SIGNING_PRIVATE_KEY does not match the pubkey in tauri.conf.json`,
    );
  }
  const key = ed25519Key(pub.subarray(10));
  const message = alg === "ED" ? createHash("blake2b512").update(data).digest() : Buffer.from(data);
  if (!cryptoVerify(null, message, key, sig.subarray(10))) throw new Error("the signature does not match the package");
  const comment = lines[2].slice("trusted comment: ".length);
  const global = Buffer.from(lines[3].trim(), "base64");
  if (!cryptoVerify(null, Buffer.concat([sig.subarray(10), Buffer.from(comment, "utf8")]), key, global)) {
    throw new Error("the trusted comment signature is invalid");
  }
}

function sameVersion(a, b) {
  return (a ?? "").replace(/^v/, "") === (b ?? "").replace(/^v/, "");
}

// ---------------------------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------------------------

/**
 * Pure: the manifest from the release assets and the text of their signatures.
 * `assets` = [{ name }], `signatures` = Map(asset name of the .sig -> signature text).
 * For each platform exactly one package must be signed for `version` (the version the updater
 * compares with the announced one) under its own file name; the result also lists the chosen
 * package of each platform in `packages` (not part of latest.json).
 */
/**
 * tauri-action renames the macOS package after signing (`FlussoMCP.app.tar.gz` becomes
 * `FlussoMCP_aarch64.app.tar.gz`), so the signed name may lack the architecture suffix.
 */
function sameFile(signed, asset) {
  return signed === asset || signed === asset.replace(/_(aarch64|x64|x86_64|universal)(?=\.app\.tar\.gz$)/, "");
}

export function buildManifest({ repo, tag, version, notes, pubDate, assets, signatures }) {
  const names = new Set(assets.map((a) => a.name));
  const platforms = {};
  const packages = [];
  const problems = [];
  for (const p of [...PLATFORMS, ...OPTIONAL_PLATFORMS]) {
    const required = PLATFORMS.includes(p);
    const candidates = assets.map((a) => a.name).filter((n) => p.match.test(n) && names.has(`${n}.sig`) && signatures.get(`${n}.sig`)?.trim());
    const signedFor = new Map();
    const matching = candidates.filter((n) => {
      try {
        const f = trustedFields(signatures.get(`${n}.sig`));
        signedFor.set(n, f.get("version") ?? "(none)");
        return sameVersion(f.get("version"), version) && (!f.has("file") || sameFile(f.get("file"), n));
      } catch {
        signedFor.set(n, "(unreadable signature)");
        return false;
      }
    });
    if (matching.length !== 1) {
      if (!required && candidates.length === 0) continue;
      const seen = candidates.map((n) => `${n} -> ${signedFor.get(n)}`).join(", ");
      problems.push(
        matching.length === 0
          ? `${p.label}: no package signed for ${version}${seen ? ` (found ${seen})` : ""}`
          : `${p.label}: several packages signed for ${version} (${matching.join(", ")})`,
      );
      continue;
    }
    const pkg = matching[0];
    const signature = signatures.get(`${pkg}.sig`).trim();
    const url = `https://github.com/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(pkg)}`;
    for (const key of p.keys) platforms[key] = { signature, url };
    packages.push({ label: p.label, name: pkg, signature });
  }
  if (problems.length) throw new Error(`update packages not usable: ${problems.join("; ")}`);
  return { manifest: { version, notes, pub_date: pubDate, platforms }, packages };
}

/** Semver-ish comparison of `a` and `b` (`v` optional): > 0 when `a` is newer. */
export function compareVersions(a, b) {
  const parse = (v) => {
    const [core, pre] = String(v).replace(/^v/, "").split("-", 2);
    return { nums: core.split(".").map((x) => Number.parseInt(x, 10) || 0), pre };
  };
  const x = parse(a);
  const y = parse(b);
  for (let i = 0; i < 3; i++) {
    const d = (x.nums[i] ?? 0) - (y.nums[i] ?? 0);
    if (d) return d;
  }
  if (x.pre === y.pre) return 0;
  if (x.pre === undefined) return 1;
  if (y.pre === undefined) return -1;
  return x.pre < y.pre ? -1 : 1;
}

/**
 * Release notes shown in the app: the message of an annotated tag when it says something, else
 * the notes GitHub generates from the merged changes. Never the release body, which holds the
 * install instructions meant for the release page.
 */
export function pickNotes({ tag, tagMessage, generated }) {
  const message = (tagMessage ?? "").replace(/-----BEGIN (?:PGP|SSH) SIGNATURE-----[\s\S]*$/, "").trim();
  if (message && message !== tag && message !== tag.replace(/^v/, "")) return message;
  return (generated ?? "").trim();
}

// ---------------------------------------------------------------------------------------------
// GitHub
// ---------------------------------------------------------------------------------------------

function args(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--")) continue;
    const next = argv[i + 1];
    if (next === undefined || next.startsWith("--")) out[a.slice(2)] = true;
    else out[a.slice(2)] = argv[++i];
  }
  return out;
}

function headers(token, accept, contentType) {
  return {
    Authorization: `Bearer ${token}`,
    Accept: accept,
    "X-GitHub-Api-Version": "2022-11-28",
    "User-Agent": "flussomcp-release",
    ...(contentType ? { "Content-Type": contentType } : {}),
  };
}

async function gh(token, method, url, { body, accept = "application/vnd.github+json", raw = false, contentType, allow404 = false } = {}) {
  const res = await fetch(url, {
    method,
    headers: headers(token, accept, contentType ?? (body !== undefined && !raw ? "application/json" : undefined)),
    body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
  });
  if (allow404 && res.status === 404) return null;
  if (!res.ok) throw new Error(`${method} ${url}: ${res.status} ${await res.text()}`);
  if (res.status === 204) return null;
  return accept === "application/octet-stream" ? res.text() : res.json();
}

/** Bytes of a release asset. */
async function download(token, url) {
  const res = await fetch(url, { headers: headers(token, "application/octet-stream") });
  if (!res.ok) throw new Error(`GET ${url}: ${res.status}`);
  return Buffer.from(await res.arrayBuffer());
}

async function tagMessage(token, api, tag) {
  const ref = await gh(token, "GET", `${api}/git/ref/tags/${encodeURIComponent(tag)}`, { allow404: true });
  if (!ref || ref.object?.type !== "tag") return null;
  return (await gh(token, "GET", `${api}/git/tags/${ref.object.sha}`)).message ?? null;
}

async function main() {
  const a = args(process.argv.slice(2));
  if (a["self-test"]) return selfTest();
  const token = process.env.GITHUB_TOKEN;
  const repo = a.repo;
  const releaseId = a["release-id"];
  if (!token || !repo || !releaseId) throw new Error("usage: GITHUB_TOKEN=... updater-manifest.mjs --repo owner/name --release-id ID [--publish]");
  const api = `https://api.github.com/repos/${repo}`;
  const appVersion = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).version;
  const pubkey = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8")).plugins.updater.pubkey;

  const release = await gh(token, "GET", `${api}/releases/${releaseId}`);
  const tag = release.tag_name;
  const version = tag.replace(/^v/, "");
  if (version !== appVersion) throw new Error(`tag ${tag} does not match the app version ${appVersion} in package.json: the packages are signed for ${appVersion}`);
  const assets = [];
  for (let page = 1; ; page++) {
    const batch = await gh(token, "GET", `${api}/releases/${releaseId}/assets?per_page=100&page=${page}`);
    assets.push(...batch);
    if (batch.length < 100) break;
  }
  const signatures = new Map();
  for (const asset of assets.filter((x) => x.name.endsWith(".sig"))) {
    signatures.set(asset.name, await gh(token, "GET", `${api}/releases/assets/${asset.id}`, { accept: "application/octet-stream" }));
  }
  const generated = await gh(token, "POST", `${api}/releases/generate-notes`, { body: { tag_name: tag } }).then(
    (r) => r.body,
    (e) => {
      console.warn(`cannot generate release notes: ${e instanceof Error ? e.message : e}`);
      return "";
    },
  );
  const { manifest, packages } = buildManifest({
    repo,
    tag,
    version,
    notes: pickNotes({ tag, tagMessage: await tagMessage(token, api, tag), generated }),
    pubDate: new Date().toISOString(),
    assets,
    signatures,
  });

  // What every client will check before installing: the package against the app's key.
  for (const p of packages) {
    const asset = assets.find((x) => x.name === p.name);
    try {
      verifySignature(await download(token, `${api}/releases/assets/${asset.id}`), p.signature, pubkey);
    } catch (e) {
      throw new Error(`${p.label} (${p.name}): ${e instanceof Error ? e.message : e}`);
    }
    console.log(`signature OK: ${p.name}`);
  }

  const json = JSON.stringify(manifest, null, 2);
  writeFileSync("latest.json", json);
  console.log(`latest.json for ${version}: ${Object.keys(manifest.platforms).join(", ")}`);

  // Replace any latest.json uploaded before (e.g. a re-run).
  for (const old of assets.filter((x) => x.name === "latest.json")) {
    await gh(token, "DELETE", `${api}/releases/assets/${old.id}`);
  }
  const uploadUrl = release.upload_url.replace(/\{.*\}$/, "");
  await gh(token, "POST", `${uploadUrl}?name=latest.json`, { body: json, raw: true, contentType: "application/json" });
  console.log("latest.json uploaded");

  if (a.publish) {
    // An older release published after a newer one (a re-run) must not take "latest" back.
    const latest = await gh(token, "GET", `${api}/releases/latest`, { allow404: true });
    const makeLatest = !latest || latest.id === release.id || compareVersions(tag, latest.tag_name) > 0;
    await gh(token, "PATCH", `${api}/releases/${releaseId}`, { body: { draft: false, make_latest: makeLatest ? "true" : "false" } });
    console.log(`release ${tag} published${makeLatest ? " as latest" : ` (not latest: ${latest.tag_name} is newer)`}`);
  }
}

// ---------------------------------------------------------------------------------------------
// Self-test (runs in the release workflow before the real thing)
// ---------------------------------------------------------------------------------------------

// A throwaway key made with `tauri signer generate` only for this test (its private half was
// discarded), and a signature of TEST_DATA made with `tauri signer sign --app-version 0.2.0`.
const TEST_PUBKEY =
  "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk0RUE4OUFBNTNGRThCQTUKUldTbGkvNVRxb25xbEx1aEw1UDBWQ1dUeHloejJJdlk1b0ExV0pRQ0lOODRzOUtRa0NsQUtYbjIK";
const TEST_SIGNATURE =
  "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTbGkvNVRxb25xbEZ2dzlKaU8xbGdUU1pFYTJQbVZJbEdSTlJKUC90bVNaZ3JBdEFIMXJTVEZmWGpPMHlmT08xbyt3aUlBdUE0N1FrMmRoanpRY2lXWnF4WXdvdWtPZmc4PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3NTgzMjI4CWZpbGU6Rmx1c3NvTUNQX2FhcmNoNjQuYXBwLnRhci5negl2ZXJzaW9uOjAuMi4wCm8wK3d5NDF4UC9pUmVvRWM3cFBsRXl4RmN4b2EvMkFHdGRnSFpUckRWZVZFNVhjS0VzcWZPZnpUV1pMam5SVVU2VStoUUZiN3VLMGRNNXhJRDdEVUJRPT0K";
const TEST_DATA = "hello flusso update\n";

function selfTest() {
  const check = (cond, msg) => {
    if (!cond) throw new Error(`self-test failed: ${msg}`);
  };
  const throws = (fn, re, msg) => {
    try {
      fn();
    } catch (e) {
      check(re.test(String(e)), `${msg}: ${e}`);
      return;
    }
    check(false, `${msg}: did not throw`);
  };

  // minisign verification
  verifySignature(Buffer.from(TEST_DATA), TEST_SIGNATURE, TEST_PUBKEY);
  check(trustedFields(TEST_SIGNATURE).get("version") === "0.2.0", "signed version is read");
  check(trustedFields(TEST_SIGNATURE).get("file") === "FlussoMCP_aarch64.app.tar.gz", "signed file name is read");
  throws(() => verifySignature(Buffer.from("tampered\n"), TEST_SIGNATURE, TEST_PUBKEY), /does not match the package/, "tampered package");
  const appKey = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8")).plugins.updater.pubkey;
  throws(() => verifySignature(Buffer.from(TEST_DATA), TEST_SIGNATURE, appKey), /does not match the pubkey/, "key of another signer");
  const forged = Buffer.from(TEST_SIGNATURE, "base64").toString("utf8").replace("version:0.2.0", "version:9.9.9");
  throws(() => verifySignature(Buffer.from(TEST_DATA), Buffer.from(forged).toString("base64"), TEST_PUBKEY), /trusted comment/, "edited trusted comment");

  // manifest
  const fakeSig = (file, version) =>
    Buffer.from(`untrusted comment: x\nRUSxxxx\ntrusted comment: timestamp:1\tfile:${file}\tversion:${version}\nyyyy\n`).toString("base64");
  const files = [
    "FlussoMCP_0.2.0_x64-setup.exe",
    "FlussoMCP_0.2.0_x64_en-US.msi",
    "FlussoMCP_aarch64.app.tar.gz",
    "FlussoMCP_x64.app.tar.gz",
    "FlussoMCP_0.2.0_amd64.AppImage",
    "FlussoMCP_0.2.0_amd64.deb",
  ];
  const stale = "FlussoMCP_0.1.0_x64-setup.exe";
  const assets = [stale, ...files, ...[stale, ...files].map((f) => `${f}.sig`)].map((name) => ({ name }));
  const signatures = new Map([...files.map((f) => [`${f}.sig`, `${fakeSig(f, "0.2.0")}\n`]), [`${stale}.sig`, fakeSig(stale, "0.1.0")]]);
  const input = { repo: "o/r", tag: "v0.2.0", version: "0.2.0", notes: "n", pubDate: "2026-01-01T00:00:00.000Z", assets, signatures };
  const { manifest: m, packages } = buildManifest(input);
  check(m.platforms["windows-x86_64"].url === "https://github.com/o/r/releases/download/v0.2.0/FlussoMCP_0.2.0_x64-setup.exe", "windows url (not the stale 0.1.0 asset listed first)");
  check(m.platforms["windows-x86_64-nsis"].signature === fakeSig(files[0], "0.2.0"), "windows signature (NSIS, not MSI)");
  check(m.platforms["darwin-aarch64"].signature === fakeSig(files[2], "0.2.0"), "mac arm");
  check(m.platforms["darwin-x86_64-app"].signature === fakeSig(files[3], "0.2.0"), "mac intel");
  check(m.platforms["linux-x86_64"].url.endsWith(".AppImage"), "linux appimage");
  check(m.platforms["windows-x86_64-msi"].signature === fakeSig(files[1], "0.2.0"), "msi installs update with the msi");
  check(Object.keys(m.platforms).length === 9, "nine platform keys");
  check(packages.length === 5 && !("packages" in m), "chosen packages listed apart from latest.json");
  throws(() => buildManifest({ ...input, assets: assets.filter((x) => !x.name.includes("aarch64")) }), /macOS Apple Silicon/, "a missing platform stops the release");
  throws(() => buildManifest({ ...input, tag: "v0.3.0", version: "0.3.0" }), /no package signed for 0\.3\.0/, "tag newer than the signed app version");
  const mixed = new Map(signatures);
  mixed.set(`${files[4]}.sig`, fakeSig(files[3], "0.2.0"));
  throws(() => buildManifest({ ...input, signatures: mixed }), /Linux/, "signature of another file");
  const renamed = new Map(signatures);
  renamed.set(`${files[2]}.sig`, fakeSig("FlussoMCP.app.tar.gz", "0.2.0"));
  check(buildManifest({ ...input, signatures: renamed }).manifest.platforms["darwin-aarch64"], "macOS package renamed by tauri-action after signing");

  // versions and notes
  check(compareVersions("v0.2.1", "v0.2.0") > 0 && compareVersions("0.2.0", "v0.10.0") < 0, "numeric comparison");
  check(compareVersions("0.2.0", "0.2.0-beta.1") > 0 && compareVersions("v1.0.0", "1.0.0") === 0, "pre-releases");
  check(pickNotes({ tag: "v0.2.0", tagMessage: "v0.2.0\n", generated: "## What's Changed\n- x" }).startsWith("## What's Changed"), "bare tag message falls back to generated notes");
  check(pickNotes({ tag: "v0.2.0", tagMessage: "- Nuovo\n-----BEGIN PGP SIGNATURE-----\nabc", generated: "g" }) === "- Nuovo", "annotated tag wins, signature stripped");
  check(pickNotes({ tag: "v0.2.0", tagMessage: null, generated: null }) === "", "no notes");
  console.log("updater-manifest self-test OK");
}

main().catch((e) => {
  console.error(e instanceof Error ? e.message : e);
  process.exit(1);
});
