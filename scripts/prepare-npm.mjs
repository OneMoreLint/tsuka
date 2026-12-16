#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const TARGETS = [
  {
    pkg: "darwin-arm64",
    os: ["darwin"],
    cpu: ["arm64"],
    binary: "tsuka",
    optional: true,
    description: "macOS arm64 binary for @onemorelint/tsuka",
  },
  {
    pkg: "darwin-x64",
    os: ["darwin"],
    cpu: ["x64"],
    binary: "tsuka",
    optional: true,
    description: "macOS x64 binary for @onemorelint/tsuka",
  },
  {
    pkg: "linux-x64-gnu",
    os: ["linux"],
    cpu: ["x64"],
    libc: ["glibc"],
    binary: "tsuka",
    description: "Linux x64 (glibc) binary for @onemorelint/tsuka",
  },
  {
    pkg: "linux-arm64-gnu",
    os: ["linux"],
    cpu: ["arm64"],
    libc: ["glibc"],
    binary: "tsuka",
    description: "Linux arm64 (glibc) binary for @onemorelint/tsuka",
  },
  {
    pkg: "win32-x64",
    os: ["win32"],
    cpu: ["x64"],
    binary: "tsuka.exe",
    description: "Windows x64 binary for @onemorelint/tsuka",
  },
];

function readArgs() {
  const { values } = parseArgs({
    options: {
      version: { type: "string" },
      artifacts: { type: "string" },
      out: { type: "string" },
      only: { type: "string" },
    },
  });
  if (!values.version || !values.artifacts || !values.out) {
    throw new Error(
      "Usage: node scripts/prepare-npm.mjs --version <X.Y.Z> --artifacts <dir> --out <dir> [--only pkg1,pkg2]"
    );
  }
  return values;
}

function writeJson(filePath, data) {
  fs.writeFileSync(filePath, `${JSON.stringify(data, null, 2)}\n`, "utf8");
}

function main() {
  const { version, artifacts, out, only } = readArgs();
  const artifactsDir = path.resolve(artifacts);
  const outDir = path.resolve(out);
  const onlySet = only
    ? new Set(only.split(",").map((s) => s.trim()).filter(Boolean))
    : null;
  const selectedTargets = onlySet
    ? TARGETS.filter((t) => onlySet.has(t.pkg))
    : TARGETS;
  if (onlySet && selectedTargets.length !== onlySet.size) {
    throw new Error(`Unknown target in --only=${only}`);
  }

  fs.rmSync(outDir, { recursive: true, force: true });
  fs.mkdirSync(outDir, { recursive: true });

  const licensePath = path.join(REPO_ROOT, "LICENSE");
  const mainSrcDir = path.join(REPO_ROOT, "npm", "tsuka");
  const mainPkg = JSON.parse(
    fs.readFileSync(path.join(mainSrcDir, "package.json"), "utf8")
  );
  const sharedRepository = {
    type: mainPkg.repository.type,
    url: mainPkg.repository.url,
  };

  const builtTargets = [];
  for (const target of selectedTargets) {
    const srcBinary = path.join(artifactsDir, `bin-${target.pkg}`, target.binary);
    if (!fs.existsSync(srcBinary)) {
      if (target.optional && !onlySet) {
        console.warn(`Skipping optional target ${target.pkg} (binary not built: ${srcBinary})`);
        continue;
      }
      throw new Error(`Missing built binary for ${target.pkg}: ${srcBinary}`);
    }
    builtTargets.push(target);

    const pkgDir = path.join(outDir, target.pkg);
    const binDir = path.join(pkgDir, "bin");
    fs.mkdirSync(binDir, { recursive: true });

    const destBinary = path.join(binDir, target.binary);
    fs.copyFileSync(srcBinary, destBinary);
    if (!target.binary.endsWith(".exe")) {
      fs.chmodSync(destBinary, 0o755);
    }

    fs.copyFileSync(licensePath, path.join(pkgDir, "LICENSE"));

    const pkgJson = {
      name: `@onemorelint/tsuka-${target.pkg}`,
      version,
      description: target.description,
      license: mainPkg.license,
      repository: sharedRepository,
      homepage: mainPkg.homepage,
      bugs: mainPkg.bugs,
      os: target.os,
      cpu: target.cpu,
      ...(target.libc ? { libc: target.libc } : {}),
      preferUnplugged: true,
      files: ["bin/", "LICENSE"],
      publishConfig: mainPkg.publishConfig,
    };
    writeJson(path.join(pkgDir, "package.json"), pkgJson);
  }

  if (onlySet) {
    console.log(
      `Prepared ${builtTargets.length} platform packages (${builtTargets.map((t) => t.pkg).join(", ")}) for @onemorelint/tsuka@${version} in ${outDir}`
    );
    return;
  }

  // Prepare the main @onemorelint/tsuka wrapper package. Always declare all platform
  // optionalDependencies so a late-finishing macOS job can publish darwin packages
  // afterwards without re-publishing the wrapper package.
  const mainOutDir = path.join(outDir, "tsuka");
  const mainBinDir = path.join(mainOutDir, "bin");
  fs.mkdirSync(mainBinDir, { recursive: true });

  mainPkg.version = version;
  mainPkg.optionalDependencies = Object.fromEntries(
    TARGETS.map((t) => [`@onemorelint/tsuka-${t.pkg}`, version])
  );
  writeJson(path.join(mainOutDir, "package.json"), mainPkg);

  const destJs = path.join(mainBinDir, "tsuka.js");
  fs.copyFileSync(path.join(mainSrcDir, "bin", "tsuka.js"), destJs);
  fs.chmodSync(destJs, 0o755);

  fs.copyFileSync(licensePath, path.join(mainOutDir, "LICENSE"));

  // Rewrite relative GitHub links in README.md so npmjs.com renders images and links cleanly.
  const readme = fs
    .readFileSync(path.join(REPO_ROOT, "README.md"), "utf8")
    .replace(
      /(src|srcset)="(assets\/[^"]+)"/g,
      `$1="https://raw.githubusercontent.com/OneMoreLint/tsuka/v${version}/$2"`
    )
    .replace(
      /\((docs\/rules\/[^)]+|AGENTS\.md|LICENSE)\)/g,
      `(https://github.com/OneMoreLint/tsuka/blob/v${version}/$1)`
    );
  fs.writeFileSync(path.join(mainOutDir, "README.md"), readme, "utf8");

  console.log(
    `Prepared @onemorelint/tsuka@${version} and ${builtTargets.length} platform packages in ${outDir}`
  );
}

main();
