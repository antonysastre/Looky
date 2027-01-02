#!/bin/sh
set -eu

cd "$(git rev-parse --show-toplevel)"
last=$(git describe --tags --match 'v[0-9]*' --abbrev=0 origin/main)
plan=$(git show origin/main:RELEASES.md 2>/dev/null || true; cat RELEASES.md 2>/dev/null || true)

git log --first-parent --reverse --format='%H %s' "$last..origin/main" -- . ':(exclude)RELEASES.md' |
  while read -r sha subject; do
    short=$(printf %.7s "$sha")
    case $plan in
      *"\`$short\`"*) ;;
      *) printf '%s %s\n' "$short" "$subject" ;;
    esac
  done
