#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const REPO_URL = "git+https://github.com/OneMoreLint/tsuka.git";
const HOMEPAGE = "https://github.com/OneMoreLint/tsuka#readme";
const BUGS_URL = "https://github.com/OneMoreLint/tsuka/issues";

const TARGETS = [
  {
    pkg: "darwin-arm64",
    os: ["darwin"],
    cpu: ["arm64"],
    binary: "tsuka",
    description: "macOS arm64 binary for @onemorelint/tsuka",
  },
  {
    pkg: "darwin-x64",
    os: ["darwin"],
    cpu: ["x64"],
    binary: "tsuka",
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

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = argv[i];
    const value = argv[i + 1];
    if (!key?.startsWith("--") || !value) {
      throw new Error(`Invalid argument near ${key ?? "(end)"}`);
    }
    args[key.slice(2)] = value;
  }
  if (!args.version || !args.artifacts || !args.out) {
    throw new Error(
      "Usage: node scripts/prepare-npm.mjs --version <X.Y.Z> --artifacts <dir> --out <dir>"
    );
  }
  return args;
}

function writeJson(filePath, data) {
  fs.writeFileSync(filePath, `${JSON.stringify(data, null, 2)}\n`, "utf8");
}

function main() {
  const { version, artifacts, out } = parseArgs(process.argv.slice(2));
  const artifactsDir = path.resolve(artifacts);
  const outDir = path.resolve(out);

  fs.rmSync(outDir, { recursive: true, force: true });
  fs.mkdirSync(outDir, { recursive: true });

  const licensePath = path.join(REPO_ROOT, "LICENSE");

  for (const target of TARGETS) {
    const srcBinary = path.join(artifactsDir, `bin-${target.pkg}`, target.binary);
    if (!fs.existsSync(srcBinary)) {
      throw new Error(`Missing built binary for ${target.pkg}: ${srcBinary}`);
    }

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
      license: "MIT",
      repository: {
        type: "git",
        url: REPO_URL,
      },
      homepage: HOMEPAGE,
      bugs: {
        url: BUGS_URL,
      },
      os: target.os,
      cpu: target.cpu,
      ...(target.libc ? { libc: target.libc } : {}),
      preferUnplugged: true,
      files: ["bin/", "LICENSE"],
      publishConfig: {
        access: "public",
      },
    };
    writeJson(path.join(pkgDir, "package.json"), pkgJson);
  }

  // Prepare the main @onemorelint/tsuka wrapper package.
  const mainSrcDir = path.join(REPO_ROOT, "npm", "tsuka");
  const mainOutDir = path.join(outDir, "tsuka");
  const mainBinDir = path.join(mainOutDir, "bin");
  fs.mkdirSync(mainBinDir, { recursive: true });

  const mainPkg = JSON.parse(
    fs.readFileSync(path.join(mainSrcDir, "package.json"), "utf8")
  );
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
      'src="assets/banner.png"',
      `src="https://raw.githubusercontent.com/OneMoreLint/tsuka/v${version}/assets/banner.png"`
    )
    .replace(
      "(rust-toolchain.toml)",
      `(https://github.com/OneMoreLint/tsuka/blob/v${version}/rust-toolchain.toml)`
    );
  fs.writeFileSync(path.join(mainOutDir, "README.md"), readme, "utf8");

  console.log(
    `Prepared @onemorelint/tsuka@${version} and ${TARGETS.length} platform packages in ${outDir}`
  );
}

main();
