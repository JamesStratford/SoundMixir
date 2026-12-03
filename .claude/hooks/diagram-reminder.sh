#!/usr/bin/env bash
# Claude Code PostToolUse hook: after Claude edits code that the architecture diagram
# describes (docs/diagram-watch.txt), remind it to keep the diagram in step.
# Reads the hook's JSON payload on stdin; prints hook JSON only when a reminder applies.

repository=$(git -C "${CLAUDE_PROJECT_DIR:-.}" rev-parse --show-toplevel 2>/dev/null) || exit 0
payload=$(cat)

# The edited file's path, from "file_path":"..." in the tool input.
file=$(printf '%s' "$payload" | sed -n 's/.*"file_path"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
[ -z "$file" ] && exit 0

# Normalise to a repository-relative path with forward slashes, case-insensitively.
file=$(printf '%s' "$file" | tr '\\' '/' | tr -s '/')
root=$(printf '%s' "$repository" | tr '\\' '/')
lower_file=$(printf '%s' "$file" | tr '[:upper:]' '[:lower:]')
lower_root=$(printf '%s' "$root" | tr '[:upper:]' '[:lower:]')
case "$lower_file" in
    "$lower_root"/*) relative="${file:${#root}+1}" ;;
    *) relative="$file" ;;
esac

watch_list="$repository/docs/diagram-watch.txt"
[ -f "$watch_list" ] || exit 0
while IFS= read -r prefix; do
    prefix="${prefix%%#*}"
    prefix="${prefix%"${prefix##*[![:space:]]}"}"
    [ -z "$prefix" ] && continue
    case "$relative" in
        "$prefix"*)
            cat <<JSON
{"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":"You edited $relative, which docs/architecture.excalidraw describes. Before committing, check the diagram still matches: update docs/architecture.excalidraw and re-render docs/architecture.png if it doesn't, or add a 'Diagram-Reviewed: <why it still holds>' trailer to the commit message. 'cargo test -p soundmixir diagram_facts' checks the concrete values it shows."}}
JSON
            exit 0
            ;;
    esac
done < "$watch_list"
exit 0
