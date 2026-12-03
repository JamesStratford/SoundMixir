#!/usr/bin/env bash
# Shared by the hooks: which staged files does the architecture diagram describe?

DIAGRAM_SOURCE="docs/architecture.excalidraw"
DIAGRAM_IMAGE="docs/architecture.png"
WATCH_LIST="docs/diagram-watch.txt"

# Prints the watched path prefixes, one per line.
watched_prefixes() {
    sed -e 's/#.*//' -e 's/[[:space:]]*$//' "$WATCH_LIST" | grep -v '^$'
}

staged_files() {
    git diff --cached --name-only --diff-filter=ACMRD
}

# Prints the staged files that the diagram describes.
staged_watched_files() {
    local prefixes
    prefixes=$(watched_prefixes)
    staged_files | while IFS= read -r file; do
        while IFS= read -r prefix; do
            case "$file" in
                "$prefix"*) echo "$file"; break ;;
            esac
        done <<< "$prefixes"
    done
}

is_staged() {
    staged_files | grep -qx "$1"
}
