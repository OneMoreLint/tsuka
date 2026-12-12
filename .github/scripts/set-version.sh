#!/usr/bin/env bash
#
# Records the released version in Cargo.toml, Cargo.lock, and npm/tsuka/package.json.
#
# The release workflow writes these in the same commit that cuts CHANGELOG.md, so the
# binary's --version output, the workspace lockfile, the npm wrapper manifest, and the
# changelog entry can never drift apart.
#
#   set-version.sh 0.1.0
#
# Idempotent: files that already record the version are left unchanged.
set -euo pipefail

version=${1:?usage: set-version.sh <version>}

fail() {
    echo "$*" >&2
    exit 1
}

case "$version" in
    v*) fail "Pass the version without the leading v, got '$version'." ;;
esac
printf '%s' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.-]+)?$' ||
    fail "'$version' is not a version; expected MAJOR.MINOR.PATCH."

[ -f Cargo.toml ] || fail "No Cargo.toml in current directory."
[ -f Cargo.lock ] || fail "No Cargo.lock in current directory."
[ -f npm/tsuka/package.json ] || fail "No npm/tsuka/package.json in current directory."

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT

# Update only the version inside [workspace.package] in Cargo.toml.
awk -v version="$version" '
    /^\[workspace\.package\]/ { in_section = 1; print; next }
    /^\[/ { in_section = 0 }
    in_section && /^version = "/ && !replaced {
        print "version = \"" version "\""
        replaced = 1
        next
    }
    { print }
    END {
        if (!replaced) {
            print "No version field found under [workspace.package] in Cargo.toml." > "/dev/stderr"
            exit 1
        }
    }
' Cargo.toml >"$tmp"
cat "$tmp" >Cargo.toml

# Keep workspace crate versions in Cargo.lock synchronized so --locked builds pass.
awk -v version="$version" '
    /^name = "(tsuka|tsuka_semantic)"$/ { want_ver = 1; print; next }
    want_ver && /^version = "/ {
        print "version = \"" version "\""
        want_ver = 0
        updated++
        next
    }
    { want_ver = 0; print }
    END {
        if (updated != 2) {
            print "Expected 2 workspace crates in Cargo.lock, updated " (updated + 0) "." > "/dev/stderr"
            exit 1
        }
    }
' Cargo.lock >"$tmp"
cat "$tmp" >Cargo.lock

# Update npm/tsuka/package.json and its platform optionalDependencies.
node -e '
const fs = require("node:fs");
const version = process.argv[1];
const file = "npm/tsuka/package.json";
const pkg = JSON.parse(fs.readFileSync(file, "utf8"));
pkg.version = version;
if (pkg.optionalDependencies) {
  for (const key of Object.keys(pkg.optionalDependencies)) {
    pkg.optionalDependencies[key] = version;
  }
}
fs.writeFileSync(file, `${JSON.stringify(pkg, null, 2)}\n`, "utf8");
' "$version"

echo "Set version to $version in Cargo.toml, Cargo.lock, and npm/tsuka/package.json."
