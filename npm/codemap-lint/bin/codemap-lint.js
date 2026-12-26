#!/usr/bin/env node
"use strict";

const { spawnSync } = require("child_process");

const PLATFORMS = {
  "linux-x64": { pkg: "@codemap-lint/linux-x64", bin: "codemap-lint" },
  "linux-arm64": { pkg: "@codemap-lint/linux-arm64", bin: "codemap-lint" },
  "darwin-x64": { pkg: "@codemap-lint/darwin-x64", bin: "codemap-lint" },
  "darwin-arm64": { pkg: "@codemap-lint/darwin-arm64", bin: "codemap-lint" },
  "win32-x64": { pkg: "@codemap-lint/win32-x64", bin: "codemap-lint.exe" },
};

const key = `${process.platform}-${process.arch}`;
const target = PLATFORMS[key];

if (!target) {
  console.error(
    `codemap-lint: unsupported platform ${key}. Install via Homebrew, uvx, or cargo.`
  );
  process.exit(1);
}

let binaryPath;
try {
  binaryPath = require.resolve(`${target.pkg}/bin/${target.bin}`);
} catch {
  console.error(
    `codemap-lint: missing optional binary package ${target.pkg}. Reinstall without --no-optional.`
  );
  process.exit(1);
}

const result = spawnSync(binaryPath, process.argv.slice(2), {
  stdio: "inherit",
});

if (result.error) {
  console.error(`codemap-lint: failed to run ${binaryPath}: ${result.error.message}`);
  process.exit(1);
}

if (result.signal) {
  process.kill(process.pid, result.signal);
}

process.exit(result.status ?? 1);
