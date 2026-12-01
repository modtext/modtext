#!/usr/bin/env bash
# Fetch what the workspace and the consumer which stands in for a user depend on.  This step may
# use the network.  Verification is then locked and offline.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fetch --locked
