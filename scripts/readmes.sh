#!/usr/bin/env bash
# Every README is written in %Text.  This writes the MarkDown beside each again from it.  The
# project's own goes in .github, where it is shown in place of one at the top.
set -euo pipefail
cd "$(dirname "$0")/.."
write() {
    cargo run --quiet -p modtext -- markdown "$1" -o "$2"
}
write README.mt .github/README.md
for readme in schema/README.mt editors/*/README.mt; do
    write "$readme" "${readme%.mt}.md"
done
