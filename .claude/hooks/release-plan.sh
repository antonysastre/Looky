#!/bin/sh
input=$(cat)
command=$(printf '%s' "$input" | jq -r '.tool_input.command // empty')
cwd=$(printf '%s' "$input" | jq -r '.cwd // empty')
cd "${cwd:-.}" || exit 0

say() {
  jq -n --arg text "$1 Finish the current request first, then run the release skill to suggest the bump and the release, and let the user choose." \
    '{hookSpecificOutput: {hookEventName: "PostToolUse", additionalContext: $text}}'
  exit 0
}

case $command in
  *"gh pr create"*) say "A pull request was opened." ;;
  *"git push"* | *"git -C "*" push"* | *"gh pr merge"*) ;;
  *) exit 0 ;;
esac

GIT_TERMINAL_PROMPT=0 git fetch -q --tags origin main 2>/dev/null
count=$(sh scripts/unplanned.sh 2>/dev/null | grep -c .)
[ "$count" -gt 0 ] && say "Commits on main missing from RELEASES.md: $count."
exit 0
