#!/usr/bin/env node
"use strict";

const { spawnSync } = require("node:child_process");

const PLATFORMS = {
  "darwin-arm64": { pkg: "@onemorelint/tsuka-darwin-arm64", bin: "bin/tsuka" },
  "darwin-x64": { pkg: "@onemorelint/tsuka-darwin-x64", bin: "bin/tsuka" },
  "linux-x64": { pkg: "@onemorelint/tsuka-linux-x64-gnu", bin: "bin/tsuka" },
  "linux-arm64": { pkg: "@onemorelint/tsuka-linux-arm64-gnu", bin: "bin/tsuka" },
  "win32-x64": { pkg: "@onemorelint/tsuka-win32-x64", bin: "bin/tsuka.exe" },
};

function isMuslLinux() {
  if (process.platform !== "linux") {
    return false;
  }
  try {
    const report = process.report && process.report.getReport();
    return !report?.header?.glibcVersionRuntime;
  } catch {
    return false;
  }
}

function resolveBinary() {
  if (process.env.TSUKA_BINARY_PATH) {
    return process.env.TSUKA_BINARY_PATH;
  }

  const key = `${process.platform}-${process.arch}`;
  const entry = PLATFORMS[key];

  if (!entry) {
    console.error(
      `tsuka: unsupported platform ${process.platform}/${process.arch}.\n` +
        "Install from source with Cargo instead:\n" +
        "  cargo install --git https://github.com/OneMoreLint/tsuka tsuka"
    );
    process.exit(2);
  }

  if (isMuslLinux()) {
    console.error(
      `tsuka: prebuilt Linux binaries currently require glibc (detected musl on ${process.arch}).\n` +
        "Install from source with Cargo instead:\n" +
        "  cargo install --git https://github.com/OneMoreLint/tsuka tsuka"
    );
    process.exit(2);
  }

  try {
    return require.resolve(`${entry.pkg}/${entry.bin}`);
  } catch {
    console.error(
      `tsuka: could not find native binary package ${entry.pkg}.\n` +
        "This usually happens if optional dependencies were skipped (e.g. --omit=optional / --no-optional).\n" +
        "Reinstall @onemorelint/tsuka with optional dependencies enabled, or install via Cargo:\n" +
        "  cargo install --git https://github.com/OneMoreLint/tsuka tsuka"
    );
    process.exit(2);
  }
}

const binaryPath = resolveBinary();
const result = spawnSync(binaryPath, process.argv.slice(2), {
  stdio: "inherit",
});

if (result.error) {
  console.error(`tsuka: failed to run ${binaryPath}: ${result.error.message}`);
  process.exit(2);
}

if (result.signal) {
  process.kill(process.pid, result.signal);
}

process.exit(result.status ?? 1);
