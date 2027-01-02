#!/bin/sh
set -eu

version=${1:-}
if ! printf '%s\n' "$version" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+'; then
  echo "Usage: sh scripts/set-version.sh 1.2.3" >&2
  exit 1
fi
export version

cd "$(dirname "$0")/.."
replace() {
  perl -0pi -e "$2 or die qq(No version in \$ARGV\n)" "$1"
}
replace package.json 's/("version": ")[^"]*/$1$ENV{version}/'
replace src-tauri/tauri.conf.json 's/("version": ")[^"]*/$1$ENV{version}/'
replace src-tauri/Cargo.toml 's/^(version = ")[^"]*/$1$ENV{version}/m'
replace src-tauri/Cargo.lock 's/(name = "looky"\nversion = ")[^"]*/$1$ENV{version}/'
